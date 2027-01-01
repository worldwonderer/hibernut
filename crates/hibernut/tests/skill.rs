//! The skill in `skills/` is installed from the main branch, apart from the
//! program: what it tells an AI to run has to exist.

use std::path::PathBuf;
use std::process::Command;

const NAME: &str = "hibernut-past-ai-sessions";

fn skill() -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../skills").join(NAME).join("SKILL.md");
    std::fs::read_to_string(p).unwrap().replace("\r\n", "\n")
}

#[test]
fn its_header_is_what_the_tools_expect() {
    let text = skill();
    let head = text.strip_prefix("---\n").unwrap().split("\n---\n").next().unwrap();
    assert!(head.starts_with(&format!("name: {NAME}\n")), "the name is that of the folder");
    let keys: Vec<&str> = head.lines().filter(|l| !l.starts_with(' ')).map(|l| l.split(':').next().unwrap()).collect();
    assert_eq!(keys, ["name", "description", "license", "compatibility"]);
    let about: Vec<&str> = head.lines().skip_while(|l| *l != "description: >-").skip(1).take_while(|l| l.starts_with("  ")).map(str::trim).collect();
    let about = about.join(" ");
    assert!((100..=1024).contains(&about.chars().count()) && !about.contains(['<', '>']), "{about}");
}

#[test]
fn its_commands_exist() {
    let text = skill();
    let mut n = 0;
    for line in text.split("```").skip(1).step_by(2).flat_map(str::lines).filter(|l| l.starts_with("hibernut ")) {
        let line = line.split(" #").next().unwrap();
        let sub = line.split_whitespace().nth(1).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_hibernut")).args([sub, "--help"]).env("HIBERNUT_LANG", "en").output().unwrap();
        assert!(out.status.success(), "{line}");
        let help = String::from_utf8(out.stdout).unwrap();
        for flag in line.split_whitespace().filter(|w| w.starts_with("--")) {
            assert!(help.split_whitespace().any(|w| w.trim_end_matches(',') == flag), "{line}: no {flag}");
        }
        // It only looks: what changes something is a dry run.
        assert!(!["archive", "restore"].contains(&sub) || line.contains("--dry-run"), "{line}");
        assert!(["recall", "show", "usage", "status", "archive", "restore"].contains(&sub), "{line}");
        n += 1;
    }
    assert!(n >= 7, "{n}");
}
