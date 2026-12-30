//! `ROUNDHOUSE_MONGO_TEST_URL`: the MongoDB server a test runs against,
//! as `mongodb://host:port` without a database.
//!
//! A test that needs MongoDB asks `mongo_test_db(name)` for it, and gets
//! the server's URL and a database name of its own, unique to the test and
//! the process. The program under test creates the database by writing to
//! it, and drops it when it finishes. Without the variable, or without the
//! `mongo` gem on this Ruby, the prerequisite is missing: the test passes
//! without running, or fails under ROUNDHOUSE_REQUIRE_PREREQUISITES
//! (tests/support/prerequisite.rs).
//!
//! Locally:
//!
//!   ROUNDHOUSE_MONGO_TEST_URL=mongodb://127.0.0.1:27017 cargo test --test NAME
#![allow(dead_code)]

#[path = "prerequisite.rs"]
mod prerequisite;

use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const URL_VAR: &str = "ROUNDHOUSE_MONGO_TEST_URL";

/// The server, and the disposable database one test runs in.
pub struct MongoTestDb {
    pub url: String,
    pub database: String,
}

/// The test's database, or `None` when a prerequisite is missing.
pub fn mongo_test_db(test: &str) -> Option<MongoTestDb> {
    let url = std::env::var(URL_VAR).unwrap_or_default();
    if url.is_empty() {
        prerequisite::missing(&format!("a MongoDB server in {URL_VAR}"));
        return None;
    }
    let gem = Command::new("ruby").args(["-e", "require 'mongo'"]).output();
    if !gem.is_ok_and(|out| out.status.success()) {
        prerequisite::missing("the mongo gem");
        return None;
    }
    Some(MongoTestDb { url: url.trim_end_matches('/').to_string(), database: database_name(test) })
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
