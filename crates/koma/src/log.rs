//! Structured logs: one JSON object per line on stderr, or in a file
//! ([`to_file`]: the Windows service, whose stderr nobody sees).
//!
//! Deliberately tiny. On stderr, timestamps come from the container runtime.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Names the log file of a worker whose server logs to one.
pub const FILE: &str = "KOMA_LOG_FILE";
/// Past this size a log file is set aside as `<name>.1`, instead of the one
/// before.
const MAX_BYTES: u64 = 10 << 20;

static TO: OnceLock<PathBuf> = OnceLock::new();

/// Logs to `file` from now on, panics included.
pub fn to_file(file: PathBuf) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    append(&file, "")?;
    let _ = TO.set(file);
    std::panic::set_hook(Box::new(|p| error("panicked", &[("why", &p.to_string())])));
    Ok(())
}

/// The file logged to, if it is one.
pub fn file() -> Option<&'static Path> {
    TO.get().map(PathBuf::as_path)
}

/// Opened for each line: the server and the worker share the file, and
/// either may set it aside.
fn append(file: &Path, text: &str) -> io::Result<()> {
    if std::fs::metadata(file).is_ok_and(|m| m.len() > MAX_BYTES) {
        let mut aside = file.as_os_str().to_owned();
        aside.push(".1");
        let _ = std::fs::rename(file, aside);
    }
    std::fs::File::options()
        .create(true)
        .append(true)
        .open(file)?
        .write_all(text.as_bytes())
}

fn say(level: &str, msg: &str, fields: &[(&str, &str)]) {
    let Some(file) = file() else {
        eprintln!("{}", line(level, msg, fields));
        return;
    };
    let now = crate::accounts::now();
    let secs = now.rem_euclid(86_400);
    let at = format!(
        "{} {:02}:{:02}:{:02} UTC",
        crate::html::date(now),
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    );
    let fields: Vec<(&str, &str)> = [("at", at.as_str())]
        .into_iter()
        .chain(fields.iter().copied())
        .collect();
    let _ = append(file, &(line(level, msg, &fields) + "\n"));
}

pub fn info(msg: &str, fields: &[(&str, &str)]) {
    say("info", msg, fields);
}

pub fn error(msg: &str, fields: &[(&str, &str)]) {
    say("error", msg, fields);
}

/// Formats one log line, e.g. `{"level":"info","msg":"listening","addr":"[::]:8080"}`.
pub fn line(level: &str, msg: &str, fields: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(64);
    out.push('{');
    push_pair(&mut out, "level", level);
    out.push(',');
    push_pair(&mut out, "msg", msg);
    for (key, value) in fields {
        out.push(',');
        push_pair(&mut out, key, value);
    }
    out.push('}');
    out
}

fn push_pair(out: &mut String, key: &str, value: &str) {
    push_str(out, key);
    out.push(':');
    push_str(out, value);
}

fn push_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::{MAX_BYTES, append, line};

    #[test]
    fn a_long_file_is_set_aside() {
        let dir = std::env::temp_dir().join(format!("koma-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("koma.log");
        std::fs::File::create(&file)
            .unwrap()
            .set_len(MAX_BYTES + 1)
            .unwrap();
        append(&file, "one\n").unwrap();
        append(&file, "two\n").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\ntwo\n");
        let aside = std::fs::metadata(dir.join("koma.log.1")).unwrap();
        assert_eq!(aside.len(), MAX_BYTES + 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn escapes_json() {
        assert_eq!(
            line("info", "say \"hi\"\n", &[("path", "C:\\x\u{1}")]),
            r#"{"level":"info","msg":"say \"hi\"\n","path":"C:\\x\u0001"}"#
        );
    }
}
