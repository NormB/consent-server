// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The members of a request as they came. Each is there as often as it was sent: which one of two
//! counts is a question that nobody may answer by chance.

use std::fmt;

use serde::de::{
    Deserialize, DeserializeOwned, Deserializer, Error, MapAccess, SeqAccess, Visitor,
};
use serde_json::Value;

use crate::error::Refusal;
use crate::json_error;

/// What is wrong with a value of another type.
pub(crate) const WRONG_TYPE: &str = "a value has the wrong type or form";

/// JSON in which an object can have a name twice.
#[derive(Debug, Clone)]
pub(crate) enum Tree {
    Object(Vec<(String, Self)>),
    List(Vec<Self>),
    Value(Value),
}

impl Default for Tree {
    fn default() -> Self {
        Self::Value(Value::Null)
    }
}

impl Tree {
    #[cfg(feature = "witness")]
    pub(crate) const fn is_object(&self) -> bool {
        matches!(self, Self::Object(_))
    }

    #[cfg(feature = "witness")]
    pub(crate) fn members(&self) -> &[(String, Self)] {
        if let Self::Object(members) = self { members } else { &[] }
    }

    #[cfg(feature = "witness")]
    pub(crate) fn items(&self) -> &[Self] {
        if let Self::List(items) = self { items } else { &[] }
    }

    /// Each member with this name.
    #[cfg(feature = "witness")]
    pub(crate) fn all(&self, name: &str) -> impl Iterator<Item = &Self> {
        self.members().iter().filter(move |(one, _)| one == name).map(|(_, value)| value)
    }

    /// A text, a number, true, false or null.
    #[cfg(feature = "witness")]
    pub(crate) const fn value(&self) -> Option<&Value> {
        if let Self::Value(value) = self { Some(value) } else { None }
    }
}

impl From<Tree> for Value {
    fn from(tree: Tree) -> Self {
        match tree {
            Tree::Object(members) => {
                members.into_iter().map(|(name, value)| (name, Self::from(value))).collect()
            }
            Tree::List(items) => items.into_iter().map(Self::from).collect(),
            Tree::Value(value) => value,
        }
    }
}

/// A request that can have a stop in it, or say who is in a call. What is wrong with one member
/// must not lose what another one says, so the request is read member by member, and `wrong` is
/// said after the stop is filed.
#[derive(Debug)]
pub(crate) struct Members {
    /// Those that nobody has asked for yet.
    rest: Vec<(String, Tree)>,
    /// The names that were asked for.
    asked: Vec<&'static str>,
    /// The first thing that is wrong.
    pub(crate) wrong: Option<Refusal>,
}

impl Members {
    pub(crate) fn wrong(&mut self, name: &str, why: &str) {
        let refusal = || Refusal::new(400, "bad-request", format!("{name}: {why}"));
        self.wrong.get_or_insert_with(refusal);
    }

    /// Whether a member is there and says anything.
    pub(crate) fn has(&self, name: &str) -> bool {
        let is_null = |value: &Tree| matches!(value, Tree::Value(Value::Null));
        self.rest.iter().any(|(one, value)| one == name && !is_null(value))
    }

    /// The same as [`one`](Self::one), but what is said in more than one way, or in a way that
    /// cannot be read, is this value.
    pub(crate) fn widest<T: DeserializeOwned>(&mut self, name: &'static str, wide: T) -> Option<T> {
        let is_said = self.has(name);
        self.one(name).or_else(|| is_said.then_some(wide))
    }

    /// Takes out each member with this name.
    pub(crate) fn take(&mut self, name: &'static str) -> Vec<Tree> {
        self.asked.push(name);
        let taken = self.rest.extract_if(.., |(one, _)| one == name);
        taken.map(|(_, value)| value).collect()
    }

    /// What a member says, if it is there once, or more than once with the same value, and can be
    /// read. For whom or for what a stop is can then only become more.
    pub(crate) fn one<T: DeserializeOwned>(&mut self, name: &'static str) -> Option<T> {
        let mut values = self.take(name).into_iter().map(Value::from);
        let first = values.next()?;
        let others: Vec<_> = values.collect();
        if !others.is_empty() {
            self.wrong(name, "it is there twice");
            if others.iter().any(|other| *other != first) {
                return None;
            }
        }
        serde_json::from_value(first).unwrap_or_else(|error| {
            self.wrong(name, &json_error::problem(&error));
            None
        })
    }

    /// Whether a member is true, or can be meant so: a child.
    pub(crate) fn is_or_may_be(&mut self, name: &'static str) -> bool {
        self.widest(name, true).unwrap_or_default()
    }

    /// Every member was asked for. What is left is not known here.
    pub(crate) fn end(self) -> Option<Refusal> {
        self.wrong.or_else(|| {
            let (name, _) = self.rest.first()?;
            let known: Vec<_> = self.asked.iter().map(|name| format!("`{name}`")).collect();
            let text =
                format!("{}, expected one of {}", json_error::unknown(name), known.join(", "));
            Some(Refusal::new(400, "bad-request", text))
        })
    }
}

impl<'de> Deserialize<'de> for Members {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        match Tree::deserialize(from)? {
            Tree::Object(members) => Ok(Self { rest: members, asked: Vec::new(), wrong: None }),
            _ => Err(D::Error::custom("this is no object")),
        }
    }
}

/// Reads a request by its members.
macro_rules! read_by_members {
    ($name:ty) => {
        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                crate::members::Members::deserialize(from).map(Self::read)
            }
        }
    };
}
pub(crate) use read_by_members;

impl<'de> Deserialize<'de> for Tree {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Reader;
        impl<'de> Visitor<'de> for Reader {
            type Value = Tree;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("JSON")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut from: A) -> Result<Tree, A::Error> {
                let mut members = Vec::new();
                while let Some(member) = from.next_entry()? {
                    members.push(member);
                }
                Ok(Tree::Object(members))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut from: A) -> Result<Tree, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = from.next_element()? {
                    items.push(item);
                }
                Ok(Tree::List(items))
            }

            fn visit_bool<E: Error>(self, value: bool) -> Result<Tree, E> {
                Ok(Tree::Value(value.into()))
            }

            fn visit_i64<E: Error>(self, value: i64) -> Result<Tree, E> {
                Ok(Tree::Value(value.into()))
            }

            fn visit_u64<E: Error>(self, value: u64) -> Result<Tree, E> {
                Ok(Tree::Value(value.into()))
            }

            fn visit_f64<E: Error>(self, value: f64) -> Result<Tree, E> {
                Ok(Tree::Value(value.into()))
            }

            fn visit_str<E: Error>(self, value: &str) -> Result<Tree, E> {
                Ok(Tree::Value(value.into()))
            }

            fn visit_unit<E: Error>(self) -> Result<Tree, E> {
                Ok(Tree::Value(Value::Null))
            }
        }
        from.deserialize_any(Reader)
    }
}
