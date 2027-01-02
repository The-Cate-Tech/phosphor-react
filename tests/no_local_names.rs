// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2027 Dennis Walter Godowsky
//! Nothing that names a real computer or account belongs in this repository:
//! no terminal prompt, home folder, private network address or tailnet name.
//! A pasted terminal line is how they get in. This test can't know the real
//! names, and must not, so it allows a short list of made-up ones and fails on
//! any other. It doesn't read pictures or commit messages.

use std::process::Command;

/// Made-up account names that may appear in a home folder path or a prompt.
const ACCOUNTS: [&str; 3] = ["alex", "you", "user"];
const TAILNET: &str = "tail1234.ts.net";
const TAILNET_ADDRESS: &str = "100.101.102.103";

fn word_before(text: &str, at: usize) -> &str {
    let start = text[..at].rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')).map_or(0, |i| i + 1);
    &text[start..at]
}

fn word_after(text: &str, from: usize) -> &str {
    let rest = &text[from..];
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).unwrap_or(rest.len());
    &rest[..end]
}

/// `a.b.c.d` starting at `from`, if that is what stands there.
fn ipv4(text: &str, from: usize) -> Option<[u8; 4]> {
    let rest = &text[from..];
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
    let parts: Vec<&str> = rest[..end].trim_end_matches('.').split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut out = [0u8; 4];
    for (i, p) in parts.iter().enumerate() {
        out[i] = p.parse().ok()?;
    }
    Some(out)
}

fn problems(line: &str) -> Vec<String> {
    let mut found = Vec::new();
    // /home/NAME/
    for (i, _) in line.match_indices("/home/") {
        let name = word_after(line, i + 6);
        if !name.is_empty() && !ACCOUNTS.contains(&name) && line[i + 6 + name.len()..].starts_with('/') {
            found.push(format!("a home folder of \"{name}\""));
        }
    }
    // account@computer:~$  or  account@computer:/path
    for (i, _) in line.match_indices('@') {
        let (who, host) = (word_before(line, i), word_after(line, i + 1));
        let after = &line[i + 1 + host.len()..];
        if !who.is_empty() && !host.is_empty() && (after.starts_with(":~") || after.starts_with(":/")) && !ACCOUNTS.contains(&who) && who != "git" {
            found.push("a terminal prompt".to_string());
        }
    }
    // tailnet names
    for (i, _) in line.match_indices(".ts.net") {
        if !line[..i + 7].ends_with(TAILNET) {
            found.push("a tailnet name".to_string());
        }
    }
    // private and tailnet addresses
    let bytes = line.as_bytes();
    for i in 0..bytes.len() {
        if !bytes[i].is_ascii_digit() || (i > 0 && (bytes[i - 1].is_ascii_digit() || bytes[i - 1] == b'.')) {
            continue;
        }
        let Some(a) = ipv4(line, i) else { continue };
        let lan = a[0] == 10 || (a[0] == 192 && a[1] == 168) || (a[0] == 172 && (16..32).contains(&a[1]));
        let tail = a[0] == 100 && (64..128).contains(&a[1]);
        if lan || (tail && !line[i..].starts_with(TAILNET_ADDRESS)) {
            found.push(format!("a private network address ({}.{}.x.x)", a[0], a[1]));
        }
    }
    found
}

#[test]
fn the_check_itself_works() {
    assert!(problems("see /home/alex/Videos and /home/you/x").is_empty());
    assert_eq!(problems("see /home/someone/Videos").len(), 1);
    assert_eq!(problems("someone@box:~$ ls").len(), 1);
    assert!(problems("mail me at a@b.example, clone git@github.com:x/y").is_empty());
    assert_eq!(problems("ssh box.tail9999.ts.net").len(), 1);
    assert!(problems("ssh desktop.tail1234.ts.net at 100.101.102.103").is_empty());
    assert_eq!(problems("it is at 192.168.1.20").len(), 1);
    assert_eq!(problems("it is at 100.77.1.2 or 10.0.0.5").len(), 2);
    assert!(problems("192.0.2.7, version 10.3.1, 1920.1080, 0.1.2.3").is_empty());
}

#[test]
fn no_file_names_a_real_computer_or_account() {
    // Only in a git checkout; a source tarball has nothing to list.
    let Ok(out) = Command::new("git").args(["ls-files", "-z"]).current_dir(env!("CARGO_MANIFEST_DIR")).output() else { return };
    if !out.status.success() {
        return;
    }
    let mut bad = Vec::new();
    for name in String::from_utf8_lossy(&out.stdout).split('\0').filter(|n| !n.is_empty()) {
        if name.starts_with("vendor/") || name == "Cargo.lock" || name == "tests/no_local_names.rs" {
            continue;
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(name);
        // Pictures and other binary files aren't text; they are looked at by hand.
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        for (n, line) in text.lines().enumerate() {
            for p in problems(line) {
                bad.push(format!("{name}:{}: {p}", n + 1));
            }
        }
    }
    assert!(bad.is_empty(), "replace these with made-up names:\n{}", bad.join("\n"));
}
