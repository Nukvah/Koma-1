//! `cargo xtask fixtures <dir> [--speed | --fuzz]`: writes the made-up test
//! library, with `--speed` the one the browser speed run reads, or with
//! `--fuzz` seeds for the fuzz targets of the newer formats, a folder each.

use std::path::Path;

pub fn run(args: &[String]) -> Result<(), String> {
    let (dir, speed) = match args {
        [dir] => (dir, false),
        [dir, flag] if flag == "--speed" => (dir, true),
        [dir, flag] if flag == "--fuzz" => {
            let root = Path::new(dir);
            let n = koma_fixtures::seeds::write(root).map_err(|e| format!("{dir}: {e}"))?;
            println!("wrote {n} fuzz seeds to {}", root.display());
            return Ok(());
        }
        _ => return Err("usage: cargo xtask fixtures <dir> [--speed | --fuzz]".into()),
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
