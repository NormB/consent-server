// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The program `consent-server`: see the README of the crate.

mod rules_file;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use consent::{About, Parties, PurposeRule};

const NOT_BUILT: &str = "\
This is no server yet: it opens no port, stores nothing and answers no \
question. It only checks a file of rules.";

/// Will answer "may I?" before a conversation is recorded, used, shared or
/// kept.
#[derive(Debug, Parser)]
#[command(version, after_help = NOT_BUILT)]
struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Read a file of rules, say what each purpose asks for, and warn about
    /// weak ones.
    CheckRules {
        /// The rules, in TOML.
        file: PathBuf,
    },
}

fn main() -> ExitCode {
    let Command::CheckRules { file } = Arguments::parse().command;
    match rules_file::read(&file) {
        Ok(rules) => {
            println!("rules, version {}", rules.version());
            for (purpose, rule) in rules.iter() {
                println!("{purpose}: {}", describe(rule));
            }
            for purpose in rules.weak() {
                eprintln!("warning: {purpose}: whoever says a person's name can agree for them");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("consent-server: {}: {error}", file.display());
            ExitCode::FAILURE
        }
    }
}

fn describe(rule: &PurposeRule) -> String {
    let about = match rule.about {
        About::Participant => "the participant",
        _ => "the person",
    };
    let parties = match rule.parties {
        Parties::One => "one party",
        _ => "all parties",
    };
    let age = match rule.max_age_s {
        0 => "ask before each act".to_owned(),
        seconds => format!("ask again within {seconds} s"),
    };
    let other = if rule.refuse_same_number { ", not by the calling number" } else { "" };
    format!("about {about}, level {}, {parties}, {age}{other}", rule.level.number())
}
