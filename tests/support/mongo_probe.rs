//! `ROUNDHOUSE_MONGO_TEST_URL`: the MongoDB server a test runs against,
//! as `mongodb://host:port` without a database.
//!
//! A test that needs MongoDB asks `mongo_test_db(name)` for it, and gets
//! the server's URL and a database name of its own, unique to the test and
//! the process. The program under test creates the database by writing to
//! it, and drops it when it finishes. Without the variable, or without the
//! `mongo` gem on this Ruby, the test prints why and passes without running.
//! With `ROUNDHOUSE_MONGO_TEST_REQUIRED` also set, as the job that provides
//! the server sets it, the test fails instead: PostgreSQL's pair
//! (pg_test_url.rs), so that ci.yml's unit job needs no MongoDB.
//!
//! Locally:
//!
//!   ROUNDHOUSE_MONGO_TEST_URL=mongodb://127.0.0.1:27017 cargo test --test NAME
#![allow(dead_code)]

use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const URL_VAR: &str = "ROUNDHOUSE_MONGO_TEST_URL";
pub const REQUIRED_VAR: &str = "ROUNDHOUSE_MONGO_TEST_REQUIRED";

/// The server, and the disposable database one test runs in.
pub struct MongoTestDb {
    pub url: String,
    pub database: String,
}

/// The test's database, or `None` when a prerequisite is missing.
pub fn mongo_test_db(test: &str) -> Option<MongoTestDb> {
    let url = std::env::var(URL_VAR).unwrap_or_default();
    if url.is_empty() {
        missing(test, &format!("{URL_VAR} is unset; set it to a server, as mongodb://host:port"));
        return None;
    }
    let gem = Command::new("ruby").args(["-e", "require 'mongo'"]).output();
    if !gem.is_ok_and(|out| out.status.success()) {
        missing(test, "this Ruby can't require the mongo gem");
        return None;
    }
    Some(MongoTestDb { url: url.trim_end_matches('/').to_string(), database: database_name(test) })
}

fn missing(test: &str, what: &str) {
    let required = std::env::var(REQUIRED_VAR).is_ok_and(|v| !v.is_empty());
    assert!(!required, "{test}: {REQUIRED_VAR} is set, but {what}");
    eprintln!("skipped {test}: {what}");
}

/// `rh_<test>_<pid>_<n>`, within MongoDB's 63 bytes.
pub fn database_name(test: &str) -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let suffix = format!("_{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let mut stem: String =
        test.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    stem.truncate(63 - "rh_".len() - suffix.len());
    format!("rh_{stem}{suffix}")
}
