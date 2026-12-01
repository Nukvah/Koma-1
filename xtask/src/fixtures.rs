//! `cargo xtask fixtures <dir> [--speed]`: writes the made-up test library,
//! or with `--speed` the one the browser speed run reads.

use std::path::Path;

pub fn run(args: &[String]) -> Result<(), String> {
    let (dir, speed) = match args {
        [dir] => (dir, false),
        [dir, flag] if flag == "--speed" => (dir, true),
        _ => return Err("usage: cargo xtask fixtures <dir> [--speed]".into()),
    };
    let root = Path::new(dir);
    if speed {
        let books = koma_fixtures::speed::write(root).map_err(|e| format!("{dir}: {e}"))?;
        println!(
            "wrote {books} made-up books for the speed run to {}",
            root.display()
        );
        return Ok(());
    }
    let books = koma_fixtures::library::write(root).map_err(|e| format!("{dir}: {e}"))?;
    for book in &books {
        println!("{:>3} pages  {}", book.pages.len(), book.path);
    }
    println!("wrote {} made-up books to {}", books.len(), root.display());
    Ok(())
}
