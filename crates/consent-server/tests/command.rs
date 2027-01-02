// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The program as an operator runs it.

use std::path::Path;
use std::process::{Command, Output};

/// Runs `check-rules` on a file of its own with this text.
fn check(name: &str, text: &str) -> Output {
    let file = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&file, text).expect("the file is written");
    Command::new(env!("CARGO_BIN_EXE_consent-server"))
        .arg("check-rules")
        .arg(file)
        .output()
        .expect("the program runs")
}

#[test]
fn good_rules_are_described_and_weak_ones_named() {
    let output = check(
        "good.toml",
        "version = 3\n[purpose.record]\nabout = 'participant'\n\
         [purpose.keep]\nabout = 'person'\nrefuse_same_number = true\n\
         [purpose.share]\nabout = 'person'\nlevel = 0\nallow_weak = true\nfrom = 'record'\n\
         [purpose.train]\nabout = 'person'\nfrom = 'record'\n\
         [purpose.call-data]\nabout = 'participant'\n\
         [basis.billing]\nlawful_basis = 'contract'\nfields = ['from', 'start']\ndays = 180\n\
         document = 'section 2'\nresponsible = 'role:billing'\nreview = 9999-12-31\n\
         [[prompt]]\nid = 'hello'\nversion = 2\npurposes = ['share', 'record']\n\
         [keep]\ncall_days = 30\nrecord_days = 400\n",
    );
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "rules, version 3\n\
         call-data: about the participant, level 0, all parties, ask again within 60 s\n\
         keep: about the person, level 2, all parties, ask before each act, not by the \
         calling number\n\
         record: about the participant, level 0, all parties, ask again within 60 s\n\
         share: about the person, level 0, all parties, ask before each act, made from record\n\
         train: about the person, level 2, all parties, ask before each act, made from record\n\
         text hello, version 2: record, share\n\
         basis billing: contract, keeps from, start for 180 days without a yes, until 9999-12-31 \
         (role:billing, section 2)\n\
         Call-IDs and codes of numbers end 30 days after the call\n\
         all else ends 400 days after the last yes or no of a call has ended\n"
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "warning: share: whoever says a person's name can agree for them\n"
    );
}

#[test]
fn rules_without_a_text_or_an_end_are_named() {
    let output = check("no-text.toml", "version = 1\n[purpose.record]\nabout = 'participant'\n");
    assert!(output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    for gap in ["name no [[prompt]]", "have no call_days", "have no record_days"] {
        assert!(error.contains(&format!("warning: the rules {gap}")), "{error}");
    }
}

#[test]
fn refused_rules_have_exit_status_1_and_print_no_rule() {
    let output = check("refused.toml", "version = 1\n[purpose.share]\nabout = 'person'\nlevel = 3");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("share: only the levels 0, 1 and 2 are available"), "{error}");
}

/// Beside servers in one process this would hold their locks for a moment, so it is here.
#[test]
fn no_option_of_serve_is_about_answers() {
    let help = Command::new(env!("CARGO_BIN_EXE_consent-server"))
        .args(["serve", "--help"])
        .output()
        .expect("the program runs");
    // Whoever adds an option has to look at this list. None of them is about answers.
    let help = String::from_utf8(help.stdout).expect("a text");
    let options = help.lines().filter_map(|line| line.trim_start().split_once("--"));
    let mut names: Vec<_> = options
        .filter(|(before, _)| before.is_empty() || *before == "-h, ")
        .map(|(_, rest)| rest.split([' ', '\n']).next().unwrap_or_default().to_owned())
        .collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(
        names,
        [
            "allow-classical-tls",
            "allow-classical-tls-to-cert-hosts",
            "allow-http",
            "allow-stop-log-on-same-volume",
            "checkpoint-interval",
            "data",
            "help",
            "listen",
            "message-command",
            "metrics",
            "name",
            "rules",
            "stir-cert-host",
            "stir-test-trust",
            "stir-trust",
            "stop-log",
            "tls-cert",
            "tls-key",
            "tokens",
        ]
    );
}
