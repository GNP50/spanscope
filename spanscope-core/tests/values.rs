//! The vectors that every language package encodes too, in `conformance/values.json`.
#![cfg(feature = "ingest")]

use serde_json::Value as Json;
use spanscope_core::ingest::{fingerprint, wire::tag, Value};
use std::collections::HashSet;

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
        .collect()
}

fn with_length(out: &mut Vec<u8>, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
}

/// Two's complement of a decimal number of any size, with room for a sign bit.
fn integer(text: &str) -> Vec<u8> {
    let mut magnitude = vec![0_u8];
    for digit in text.trim_start_matches('-').bytes() {
        let mut carry = u32::from(digit - b'0');
        for byte in &mut magnitude {
            carry += u32::from(*byte) * 10;
            *byte = carry as u8;
            carry >>= 8;
        }
        if carry > 0 {
            magnitude.push(carry as u8);
        }
    }
    if magnitude.last().unwrap() & 0x80 != 0 {
        magnitude.push(0);
    }
    if text.starts_with('-') {
        let mut carry = 1;
        for byte in &mut magnitude {
            carry += u32::from(!*byte);
            *byte = carry as u8;
            carry >>= 8;
        }
    }
    magnitude
}

/// The rules of `site/src/content/docs/project/events.md`, written down a second time.
fn encode(value: &Json) -> Vec<u8> {
    let text = |at: usize| value[at].as_str().unwrap();
    let list = |at: usize| value[at].as_array().unwrap();
    let many = |tag: u8, items: &[Vec<u8>]| {
        let mut out = vec![tag];
        out.extend((items.len() as u32).to_le_bytes());
        out.extend(items.concat());
        out
    };
    let mut out = Vec::new();
    match text(0) {
        "null" => out.push(tag::NULL),
        "bool" if value[1] == true => out.push(tag::TRUE),
        "bool" => out.push(tag::FALSE),
        "integer" => {
            out.push(tag::INTEGER);
            with_length(&mut out, &integer(text(1)));
        }
        "float" => {
            out.push(tag::FLOAT);
            out.extend(bytes(text(1)).iter().rev());
        }
        "text" => {
            out.push(tag::TEXT);
            with_length(&mut out, text(1).as_bytes());
        }
        "bytes" => {
            out.push(tag::BYTES);
            with_length(&mut out, &bytes(text(1)));
        }
        "list" => return many(tag::LIST, &list(1).iter().map(encode).collect::<Vec<_>>()),
        "tuple" => return many(tag::TUPLE, &list(1).iter().map(encode).collect::<Vec<_>>()),
        "set" => {
            let mut items = list(1).iter().map(encode).collect::<Vec<_>>();
            items.sort();
            return many(tag::SET, &items);
        }
        "map" => {
            let pair = |entry: &Json| (encode(&entry[0]), encode(&entry[1]));
            let mut entries = list(1).iter().map(pair).collect::<Vec<_>>();
            entries.sort();
            let entries = entries
                .into_iter()
                .map(|(key, value)| [key, value].concat());
            return many(tag::MAP, &entries.collect::<Vec<_>>());
        }
        "object" => {
            out.push(tag::OBJECT);
            with_length(&mut out, text(1).as_bytes());
            out.extend(encode(&value[2]));
            out.extend((list(3).len() as u32).to_le_bytes());
            for field in list(3) {
                with_length(&mut out, field[0].as_str().unwrap().as_bytes());
                out.extend(encode(&field[1]));
            }
        }
        "buffer" => {
            out.push(tag::BUFFER);
            with_length(&mut out, text(1).as_bytes());
            with_length(&mut out, &bytes(text(2)));
        }
        "unobservable" => out.push(tag::UNOBSERVABLE),
        other => panic!("unknown type {other}"),
    }
    out
}

#[test]
fn every_vector_is_canonical_and_distinct() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../conformance/values.json");
    let vectors: Vec<Json> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert!(vectors.len() > 50);
    let mut prints = HashSet::new();
    for vector in &vectors {
        let expected = bytes(vector["bytes"].as_str().unwrap());
        assert_eq!(encode(&vector["value"]), expected, "{vector}");
        let decoded = Value::decode(&expected).unwrap_or_else(|| panic!("{vector}"));
        assert_eq!(
            decoded.is_unobservable(),
            vector.to_string().contains("unobservable")
        );
        assert!(prints.insert(fingerprint(&expected)), "{vector}");
        for end in 0..expected.len() {
            assert_eq!(
                Value::decode(&expected[..end]),
                None,
                "{vector} cut at {end}"
            );
        }
    }
}
