// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! `contract/openapi.json`: whether a request and its answer are in it.

use std::sync::LazyLock;

use serde_json::Value;

pub static CONTRACT: LazyLock<Value> = LazyLock::new(|| {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../contract/openapi.json");
    let text = std::fs::read_to_string(path).expect("the contract");
    serde_json::from_str(&text).expect("JSON")
});

/// What a `$ref` leads to.
pub fn resolve(value: &Value) -> &Value {
    let Some(name) = value["$ref"].as_str() else { return value };
    let path = name.strip_prefix('#').expect("a place in this file");
    resolve(CONTRACT.pointer(path).unwrap_or_else(|| panic!("{name} leads nowhere")))
}

/// Why `value` does not fit, for the parts of JSON Schema that the contract uses.
pub fn misfit(schema: &Value, value: &Value) -> Result<(), String> {
    let schema = resolve(schema);
    if let Some(all) = schema["oneOf"].as_array() {
        let wrong: Vec<_> = all.iter().filter_map(|one| misfit(one, value).err()).collect();
        let fits = all.len() - wrong.len();
        return if fits == 1 { Ok(()) } else { Err(format!("fits {fits} of: {wrong:?}")) };
    }
    let is_of = |kind: &Value| match kind.as_str().expect("a type") {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "integer" => value.is_u64(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        other => panic!("{other}: this test does not know the type"),
    };
    let kinds = match &schema["type"] {
        Value::Array(kinds) => kinds.as_slice(),
        Value::Null => return Ok(()),
        one => std::slice::from_ref(one),
    };
    if !kinds.iter().any(is_of) {
        return Err(format!("{value} is no {}", schema["type"]));
    }
    if value.is_null() {
        return Ok(());
    }
    let is_wrong = |allowed: &Value| allowed.as_array().is_some_and(|all| !all.contains(value));
    if is_wrong(&schema["enum"]) || schema.get("const").is_some_and(|only| only != value) {
        return Err(format!("{value} is not one of the words"));
    }
    for item in value.as_array().into_iter().flatten() {
        misfit(&schema["items"], item)?;
    }
    let Some(members) = value.as_object() else { return Ok(()) };
    for name in schema["required"].as_array().into_iter().flatten() {
        if !members.contains_key(name.as_str().expect("a name")) {
            return Err(format!("{name} is missing"));
        }
    }
    for (name, member) in members {
        let one = schema["properties"].get(name).unwrap_or(&schema["additionalProperties"]);
        match one {
            Value::Bool(false) => return Err(format!("{name} is not in it")),
            Value::Bool(true) | Value::Null => {}
            one => misfit(one, member).map_err(|why| format!("{name}: {why}"))?,
        }
    }
    Ok(())
}

/// The operation for a request, if there is one.
pub fn operation(method: &str, path: &str) -> Option<&'static Value> {
    let parts: Vec<_> = path.split('?').next()?.split('/').collect();
    let fits = |template: &str| {
        let names: Vec<_> = template.split('/').collect();
        names.len() == parts.len()
            && names.iter().zip(&parts).all(|(name, part)| name.starts_with('{') || name == part)
    };
    let paths = CONTRACT["paths"].as_object().expect("the paths");
    let mut found = paths.iter().filter(|(template, _)| fits(template));
    found.find_map(|(_, item)| item.get(method.to_ascii_lowercase()))
}

/// Compares an answer with the contract. If the server took the request, it has to fit too.
pub fn compare(
    (method, path, body): (&str, &str, &Value),
    (status, answer): (u16, &Value),
) -> Result<(), String> {
    let wrong = |what: &str, why: String| format!("{method} {path}: the {what}: {why}");
    let Some(operation) = operation(method, path) else {
        let is_known = status != 404 || answer["code"] != "not-found";
        return if is_known { Err(wrong("address", "it is not there".to_owned())) } else { Ok(()) };
    };
    let schema = |content: &'static Value| {
        content["content"].as_object().and_then(|all| all.values().next()).map(|one| &one["schema"])
    };
    if status != 200 {
        let schema = schema(resolve(&operation["responses"]["default"])).expect("a schema");
        return misfit(schema, answer).map_err(|why| wrong("error", why));
    }
    let good = schema(&operation["responses"]["200"]).expect("a schema");
    misfit(good, answer).map_err(|why| wrong("answer", why))?;
    match schema(&operation["requestBody"]) {
        Some(schema) if !body.is_null() => {
            misfit(schema, body).map_err(|why| wrong("request", why))
        }
        _ => Ok(()),
    }
}
