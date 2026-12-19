//! The pcc bridge. xcua shells out to `pcc.exe`, so pcc stays the single place
//! that knows how to talk to Win32; xcua only normalises its text output.
//!
//! Two modes exist because pcc answers differently per command:
//! `observe-stdio` speaks newline JSON already, while the CLI commands print
//! human text that has to be parsed.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Where pcc.exe lives. Order matters: explicit flag, then environment, then
/// the well-known checkout, then next to xcua.exe.
pub struct Pcc {
    exe: PathBuf,
}

impl Pcc {
    pub fn new(explicit: Option<&str>) -> Result<Self, String> {
        let candidates: Vec<PathBuf> = {
            let mut c = Vec::new();
            if let Some(p) = explicit {
                c.push(PathBuf::from(p));
            }
            if let Ok(p) = std::env::var("XCUA_PCC") {
                c.push(PathBuf::from(p));
            }
            if let Ok(p) = std::env::var("OPENSKY_PCC") {
                c.push(PathBuf::from(p));
            }
            // Sibling of xcua.exe: pcc\pcc.exe next to xcua.exe.
            if let Ok(self_exe) = std::env::current_exe() {
                if let Some(dir) = self_exe.parent() {
                    c.push(dir.join("pcc").join("pcc.exe"));
                    c.push(dir.join("pcc.exe"));
                }
            }
            // Project root: tools\xcua\pcc\pcc.exe. The executable lives under
            // target\{debug,release}, so walk up a few levels and try pcc\ there.
            if let Ok(self_exe) = std::env::current_exe() {
                let mut cur = self_exe.parent().map(|p| p.to_path_buf());
                for _ in 0..4 {
                    match cur {
                        Some(d) => {
                            c.push(d.join("pcc").join("pcc.exe"));
                            cur = d.parent().map(|p| p.to_path_buf());
                        }
                        None => break,
                    }
                }
            }
            c
        };
        for path in &candidates {
            if path.is_file() {
                return Ok(Pcc { exe: path.clone() });
            }
        }
        Err(format!(
            "pcc.exe not found. Pass --pcc <path>, set XCUA_PCC, or place pcc.exe beside xcua.exe. Tried: {}",
            candidates
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ))
    }

    pub fn path(&self) -> &Path {
        &self.exe
    }

    /// Run one pcc CLI command and capture stdout/stderr plus the exit code.
    fn run(&self, args: &[&str]) -> Result<Output, String> {
        let out = Command::new(&self.exe)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| format!("failed to start pcc.exe: {e}"))?;
        Ok(Output {
            code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    }

    /// Ask pcc for the primary display geometry through observe-stdio.
    pub fn bounds(&self) -> Result<(i64, i64), String> {
        let reply = self.observe_line(r#"{"op":"bounds"}"#)?;
        let width = json_i64(&reply, "width").ok_or("no width in bounds")?;
        let height = json_i64(&reply, "height").ok_or("no height in bounds")?;
        Ok((width, height))
    }

    /// One request to pcc's observe-stdio protocol. Spawns a fresh pcc each
    /// time; observe-stdio is stateless per line, so this costs one process
    /// start (~35 ms measured) and keeps xcua free of child lifetime bugs.
    pub fn observe_line(&self, request: &str) -> Result<String, String> {
        let mut child = Command::new(&self.exe)
            .arg("observe-stdio")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("failed to start pcc.exe observe-stdio: {e}"))?;
        {
            let mut stdin = child
                .stdin
                .take()
                .ok_or("pcc stdin unavailable".to_string())?;
            stdin
                .write_all(request.as_bytes())
                .and_then(|_| stdin.write_all(b"\n"))
                .map_err(|e| format!("failed to write request: {e}"))?;
        }
        let out = child
            .wait_with_output()
            .map_err(|e| format!("pcc observe-stdio failed: {e}"))?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if text.is_empty() {
            return Err(format!(
                "pcc observe-stdio returned nothing: {}",
                out.status
            ));
        }
        Ok(text)
    }

    pub fn cli(&self, args: &[&str]) -> Result<Output, String> {
        self.run(args)
    }
}

pub struct Output {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    /// pcc prints `OK   ...` / `ERROR: ...` / `FAIL ...`. A non-zero exit is
    /// authoritative, but the message is friendlier when present.
    pub fn message(&self) -> String {
        let line = self
            .stdout
            .lines()
            .chain(self.stderr.lines())
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim()
            .to_string();
        if line.is_empty() {
            format!("pcc exited with {}", self.code)
        } else {
            line
        }
    }

    pub fn is_ok(&self) -> bool {
        self.code == 0
    }
}

/// Pull one integer out of a flat JSON object. observe-stdio only emits flat
/// objects, so a linear scan is enough and avoids a parser.
pub fn json_i64(text: &str, key: &str) -> Option<i64> {
    let needle = format!("\"{key}\":");
    let start = text.find(&needle)? + needle.len();
    let rest = text[start..].trim_start();
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '-' || c == '+'))
        .unwrap_or(rest.len());
    rest[..end].trim().parse().ok()
}

/// Pull one string value out of a flat JSON object.
pub fn json_str(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":\"");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let mut out = String::new();
    let mut escaped = false;
    for c in rest.chars() {
        if escaped {
            match c {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '"' => break,
            other => out.push(other),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_flat_integers() {
        let j = r#"{"x":0,"y":0,"width":1920,"height":1080}"#;
        assert_eq!(json_i64(j, "width"), Some(1920));
        assert_eq!(json_i64(j, "height"), Some(1080));
        assert_eq!(json_i64(j, "nope"), None);
    }

    #[test]
    fn reads_negative_integers() {
        let j = r#"{"pos":-9,"size":1938}"#;
        assert_eq!(json_i64(j, "pos"), Some(-9));
    }

    #[test]
    fn reads_escaped_strings() {
        let j = r#"{"text":"a\"b\nc"}"#;
        assert_eq!(json_str(j, "text"), Some("a\"b\nc".to_string()));
    }

    #[test]
    fn keeps_chinese_intact() {
        let j = r#"{"title":"微信"}"#;
        assert_eq!(json_str(j, "title"), Some("微信".to_string()));
    }
}
