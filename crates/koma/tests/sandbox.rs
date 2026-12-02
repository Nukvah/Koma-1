//! The sandbox (M11, wave 1): a decoder runs as a child that can only read
//! the file it was given and write its pages back; one that hangs or asks
//! for too much memory fails its own read, and nothing else.

use std::fs;
use std::time::{Duration, Instant};

use koma::sandbox::{self, Error, Format, Limits};

fn file(name: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("koma-sandbox-{name}-{}", std::process::id()));
    fs::write(&p, b"anything").unwrap();
    p
}

#[test]
fn the_child_can_only_read_and_write_its_pipes() {
    let f = file("walls");
    let mut said = String::new();
    sandbox::read(
        Format::CheckWalls,
        &f,
        false,
        &Limits::default(),
        |name, _, r| {
            assert_eq!(name, "ComicInfo.xml");
            r.read_to_string(&mut said)?;
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(
        said,
        r#"<x opens="false" makes="false" connects="false" runs="false"/>"#
    );
    let _ = fs::remove_file(f);
}

#[test]
fn a_decoder_that_hangs_is_killed_in_time() {
    let f = file("hang");
    let limits = Limits {
        wall: Duration::from_secs(2),
        ..Limits::default()
    };
    let began = Instant::now();
    let got = sandbox::read(Format::CheckHang, &f, false, &limits, |_, _, _| Ok(()));
    assert!(matches!(got, Err(Error::Killed(_))), "{got:?}");
    assert!(began.elapsed() < Duration::from_secs(10));
    // Its CPU time is capped too, whatever the wall clock allows.
    let limits = Limits {
        cpu: Duration::from_secs(1),
        ..Limits::default()
    };
    let got = sandbox::read(Format::CheckHang, &f, false, &limits, |_, _, _| Ok(()));
    assert!(
        matches!(&got, Err(Error::Killed(why)) if why.contains("CPU")),
        "{got:?}"
    );
    let _ = fs::remove_file(f);
}

#[test]
fn a_decoder_that_asks_for_too_much_memory_fails_alone() {
    let f = file("memory");
    let limits = Limits {
        memory: 256 << 20,
        ..Limits::default()
    };
    let got = sandbox::read(Format::CheckMemory, &f, false, &limits, |_, _, _| Ok(()));
    assert!(got.is_err(), "{got:?}");
    let _ = fs::remove_file(f);
}
