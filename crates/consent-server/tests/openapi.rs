// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! `contract/openapi.json` against a running server: SRV-354 of docs/spec.md. The other way round,
//! each answer of the other tests is looked up in it, see `common/contract.rs`.

mod common;

use common::contract::{CONTRACT, compare, resolve};
use common::{ROLES, Server};
use consent_client::Error;
use serde_json::{Value, json};

/// Each address is there, with its method. Its right is the one that lets a token in.
#[test]
fn every_address_of_the_contract_is_there_and_needs_the_right_that_it_names() {
    let server = Server::start("contract");
    for (template, item) in CONTRACT["paths"].as_object().expect("the paths") {
        let path = template.replace("{party}", "0").replace('{', "x-").replace('}', "");
        for (method, operation) in item.as_object().expect("the methods") {
            let method = method.to_ascii_uppercase();
            let needed = operation["x-right"].as_str();
            for (role, rights) in ROLES {
                let done = server.client(role).request(&method, &path, &json!({}));
                let code = match &done {
                    Ok(_) => "",
                    Err(Error::Refused { code, .. }) => code,
                    Err(other) => panic!("{method} {path}: {other}"),
                };
                assert_ne!(code, "not-found", "{method} {path}");
                let has = |right: &str| {
                    rights.iter().any(|one| format!("{one:?}").to_lowercase() == right)
                };
                let is_let_in = needed.is_none_or(has);
                assert_eq!(code != "no-right", is_let_in, "{role}: {method} {path}: {done:?}");
            }
        }
    }
}

/// With any other method the address is not there.
#[test]
fn an_address_takes_only_the_methods_of_the_contract() {
    let server = Server::start("methods");
    for (template, item) in CONTRACT["paths"].as_object().expect("the paths") {
        let path = template.replace("{party}", "0").replace('{', "x-").replace('}', "");
        for method in ["GET", "POST", "PUT", "DELETE"] {
            if item.get(method.to_ascii_lowercase()).is_none() {
                let done = server.client("staff").request(method, &path, &json!({}));
                let is_there = !matches!(&done, Err(Error::Refused { status: 404, code, .. }) if code == "not-found");
                assert!(!is_there, "{method} {path}: {done:?}");
            }
        }
    }
}

/// Each `$ref` leads somewhere, and each name in an address is a parameter.
#[test]
fn the_contract_is_whole() {
    fn look(value: &Value) {
        resolve(value);
        match value {
            Value::Array(all) => all.iter().for_each(look),
            Value::Object(all) => all.values().for_each(look),
            _ => {}
        }
    }
    look(&CONTRACT);
    for (path, item) in CONTRACT["paths"].as_object().expect("the paths") {
        let names: Vec<_> = path.split('/').filter_map(|part| part.strip_prefix('{')).collect();
        for (method, operation) in item.as_object().expect("the methods") {
            let parameters = operation["parameters"].as_array().into_iter().flatten();
            let of_path = parameters.filter(|one| one["in"] == "path");
            let given: Vec<_> =
                of_path.map(|one| format!("{}}}", one["name"].as_str().expect("a name"))).collect();
            assert_eq!(given, names, "{method} {path}");
        }
    }
}

/// The comparison finds what is not in the contract.
#[test]
fn an_answer_that_is_not_in_the_contract_is_found() {
    let ask = json!({"purpose": "record", "session": "ses_1", "used_by": "x"});
    let position = json!({"epoch": "e", "seq": 1});
    let no = json!({"allow": false, "reasons": [{"code": "no-record", "party": 0}], "rules": 1, "position": position});
    let sent = |body| ("POST", "/v1/decisions", body);
    assert_eq!(compare(sent(&ask), (200, &no)), Ok(()));
    let problem =
        json!({"title": "Conflict", "status": 409, "code": "late", "detail": "x", "party": 1});
    assert_eq!(compare(sent(&ask), (409, &problem)), Ok(()));
    let with = |value: &Value, name: &str, new: Value| {
        let mut value = value.clone();
        value[name] = new;
        value
    };
    for (body, status, answer) in [
        (&ask, 200, with(&no, "more", json!(1))),
        (&ask, 200, with(&no, "allow", json!("no"))),
        (&ask, 200, with(&no, "reasons", json!([{"party": 0}]))),
        (&with(&ask, "who", json!("x")), 200, no.clone()),
        (&ask, 409, with(&problem, "code", json!("new-code"))),
    ] {
        assert!(compare(sent(body), (status, &answer)).is_err(), "{body} {status} {answer}");
    }
    assert!(compare(("GET", "/v1/decisions", &Value::Null), (200, &no)).is_err());
}
