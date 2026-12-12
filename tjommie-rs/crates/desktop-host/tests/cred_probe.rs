//! Rust keeps device keys exactly as the retired TypeScript desktop did (`device-keys.ts` over `credential-transport.ts`,
//! removed with the Electron app). The TypeScript side is frozen in `fixtures/ts-oracles/device-keys.json`, recorded by
//! `fixtures/ts-oracles/record.ts` (see git history) with a recording stand-in for Credential Manager: the namespace each
//! data root gets, the target and stored text of each key, what each stored text reads back as, and which names and keys
//! are refused, with the TypeScript's wording. Rust runs here over an in-memory store, so no real Credential Manager is
//! touched and nothing needs node. What this no longer checks: the credential record itself (generic type, local-machine
//! persistence, user name `Tjommie`) as the TypeScript's PowerShell wrote it into the real Credential Manager.

// The fixture's data roots are Windows paths, resolved as Node resolved them on Windows.
#![cfg(windows)]
// Tests may panic. clippy.toml allows that inside #[test] functions, but not in the helpers beside them.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::sync::Mutex;

use desktop_host::device_keys::{
    CredentialStore, DeviceKeyError, DeviceKeys, credential_namespace,
};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fixture {
    root: String,
    namespaces: Vec<Namespace>,
    sealed: Vec<Sealed>,
    deleted_target: String,
    stored_reads: Vec<StoredRead>,
    names: Vec<Name>,
    key_lengths: Vec<KeyLength>,
}

#[derive(Deserialize)]
struct Namespace {
    root: String,
    namespace: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Sealed {
    name: String,
    key_hex: String,
    target: String,
    stored: String,
}

/// A stored text and what the TypeScript read made of it: a key (`null` for none) or an error.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredRead {
    stored: String,
    key_hex: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Name {
    name: String,
    target: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeyLength {
    length: usize,
    stored_length: Option<usize>,
    error: Option<String>,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("fixtures/ts-oracles/device-keys.json"))
        .expect("device-keys.json parses")
}

fn bytes(hex: &str) -> Vec<u8> {
    hex.as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

/// An in-memory Credential Manager that remembers what was deleted.
#[derive(Default)]
struct Table {
    entries: Mutex<BTreeMap<String, String>>,
    deleted: Mutex<Vec<String>>,
}

impl Table {
    fn holding(target: &str, stored: &str) -> Self {
        let table = Self::default();
        table
            .entries
            .lock()
            .unwrap()
            .insert(target.to_owned(), stored.to_owned());
        table
    }

    fn entries(&self) -> BTreeMap<String, String> {
        self.entries.lock().unwrap().clone()
    }
}

impl CredentialStore for Table {
    fn read(&self, target: &str) -> io::Result<Option<String>> {
        Ok(self.entries.lock().unwrap().get(target).cloned())
    }

    fn write(&self, target: &str, value: &str) -> io::Result<()> {
        self.entries
            .lock()
            .unwrap()
            .insert(target.to_owned(), value.to_owned());
        Ok(())
    }

    fn delete(&self, target: &str) -> io::Result<()> {
        self.entries.lock().unwrap().remove(target);
        self.deleted.lock().unwrap().push(target.to_owned());
        Ok(())
    }
}

fn keys(fixture: &Fixture, table: Table) -> DeviceKeys<Table> {
    DeviceKeys::with_store(Path::new(&fixture.root), table).unwrap()
}

/// The TypeScript's wording for a refusal, which is also Rust's.
fn refusal(error: &str) -> DeviceKeyError {
    let refusal = match error {
        "Invalid device key." => DeviceKeyError::Invalid,
        "Device key storage is unavailable." => DeviceKeyError::Unavailable,
        other => panic!("an unexpected TypeScript error: {other}"),
    };
    assert_eq!(refusal.to_string(), error);
    refusal
}

#[test]
fn every_data_root_gets_the_namespace_the_typescript_gave_it() {
    let fixture = fixture();
    assert!(fixture.namespaces.len() >= 2);
    for case in &fixture.namespaces {
        assert_eq!(
            credential_namespace(Path::new(&case.root)).unwrap(),
            case.namespace,
            "the namespace of {}",
            case.root
        );
    }
}

#[test]
fn rust_seals_a_key_as_the_typescript_stored_it() {
    let fixture = fixture();
    for sealed in &fixture.sealed {
        let keys = keys(&fixture, Table::default());
        keys.seal(&sealed.name, &bytes(&sealed.key_hex)).unwrap();
        assert_eq!(
            keys.store().entries(),
            BTreeMap::from([(sealed.target.clone(), sealed.stored.clone())]),
            "{}",
            sealed.name
        );
    }
}

#[test]
fn rust_reads_the_key_the_typescript_stored() {
    let fixture = fixture();
    for sealed in &fixture.sealed {
        let keys = keys(&fixture, Table::holding(&sealed.target, &sealed.stored));
        let read = keys
            .read(&sealed.name)
            .unwrap()
            .expect("Rust finds the entry TypeScript wrote");
        assert_eq!(
            read.as_slice(),
            bytes(&sealed.key_hex).as_slice(),
            "{}",
            sealed.name
        );
    }
}

#[test]
fn rust_deletes_the_target_the_typescript_deleted() {
    let fixture = fixture();
    let sealed = fixture
        .sealed
        .iter()
        .find(|sealed| sealed.target == fixture.deleted_target)
        .expect("the deleted key was sealed first");
    let keys = keys(&fixture, Table::holding(&sealed.target, &sealed.stored));
    keys.delete(&sealed.name).unwrap();
    assert!(keys.store().entries().is_empty());
    assert_eq!(
        *keys.store().deleted.lock().unwrap(),
        vec![fixture.deleted_target.clone()]
    );
}

#[test]
fn rust_reads_or_refuses_each_stored_text_as_the_typescript_did() {
    let fixture = fixture();
    let first = &fixture.sealed[0];
    assert!(fixture.stored_reads.iter().any(|read| read.error.is_some()));
    for case in &fixture.stored_reads {
        let keys = keys(&fixture, Table::holding(&first.target, &case.stored));
        let read = keys
            .read(&first.name)
            .map(|key| key.map(|key| key.to_vec()));
        let expected = match &case.error {
            Some(error) => Err(refusal(error)),
            None => Ok(case.key_hex.as_deref().map(bytes)),
        };
        let shown: String = case.stored.chars().take(16).collect();
        assert_eq!(read, expected, "the stored text {shown:?}");
    }
}

#[test]
fn rust_takes_and_refuses_the_names_the_typescript_did() {
    let fixture = fixture();
    for case in &fixture.names {
        let keys = keys(&fixture, Table::default());
        let sealed = keys.seal(&case.name, &[1]);
        match (&case.target, &case.error) {
            (Some(target), None) => {
                assert_eq!(sealed, Ok(()), "{:?}", case.name);
                assert!(keys.store().entries().contains_key(target));
            }
            (None, Some(error)) => assert_eq!(sealed, Err(refusal(error)), "{:?}", case.name),
            _ => panic!("a name case has a target or an error"),
        }
    }
}

#[test]
fn rust_takes_and_refuses_the_key_lengths_the_typescript_did() {
    let fixture = fixture();
    for case in &fixture.key_lengths {
        let keys = keys(&fixture, Table::default());
        let key: Vec<u8> = (0..=255u8).cycle().take(case.length).collect();
        let sealed = keys.seal("length", &key);
        match (case.stored_length, &case.error) {
            (Some(stored_length), None) => {
                assert_eq!(sealed, Ok(()), "{} bytes", case.length);
                let entries = keys.store().entries();
                let stored = entries.values().next().expect("one entry");
                assert_eq!(stored.len(), stored_length, "{} bytes", case.length);
            }
            (None, Some(error)) => {
                assert_eq!(sealed, Err(refusal(error)), "{} bytes", case.length);
            }
            _ => panic!("a length case has a stored length or an error"),
        }
    }
}
