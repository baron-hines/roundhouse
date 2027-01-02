//! What an id is in URLs, pages and JSON, and the scaffold's pages by one.
//!
//! `tests/mongoid_oracle/params.rb` holds a controller test, which passes with
//! Rails 8.1.4 and Mongoid 9.1.1. The app it is for is emitted here, and the
//! same test passes on CRuby with the `mongo` gem and compiled by Spinel.
//!
//!   SPINEL_MONGO_REPO=https://github.com/baron-hines/spinel-mongo SPINEL_MONGO_REF=v0.3.1 \
//!   ROUNDHOUSE_MONGO_TEST_URL=mongodb://127.0.0.1:27017 \
//!   cargo test --test mongoid_params_mongo_runtime
//!
//! Without a server or one of those a test says so and passes; with
//! ROUNDHOUSE_MONGO_TEST_REQUIRED set it fails (tests/support/mongo_probe.rs).

#[path = "support/emit_and_run.rs"]
mod emit_and_run;
#[path = "support/mongo_probe.rs"]
mod mongo_probe;
#[path = "support/mongoid_documents.rs"]
mod mongoid_documents;

use std::process::Command;

use mongo_probe::{mongo_test_db, MongoTestDb};
use mongoid_documents::{tiny_mongoid, unsaved_only};
use roundhouse::project::BuildTarget;

const PARAMS: &str = include_str!("mongoid_oracle/params.rb");
const TEST: &str = "pages_controller_test";

fn app() -> emit_and_run::Overlay {
    let (_, files) = PARAMS.split_once("\n__END__\n# == ").expect("the app's files");
    files.split("\n# == ").fold(tiny_mongoid(), |app, section| {
        let (path, source) = section.split_once('\n').expect("a section's name");
        app.write(path, &format!("{source}\n"))
    })
}

fn passes(db: &MongoTestDb, mut command: Command) {
    let out = command
        .env("MONGODB_URI", format!("{}/{}", db.url, db.database))
        .env("RAILS_ENV", "test")
        .env("TZ", "UTC")
        .output()
        .expect("the test file");
    let printed = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let all = format!("PagesControllerTest: {} tests passed", PARAMS.matches("\n  test \"").count());
    assert!(out.status.success() && printed.contains(&all), "{}\n{printed}", out.status);
}

#[test]
fn ids_in_urls_and_pages_on_cruby() {
    let Some(db) = mongo_test_db("ids_in_urls_and_pages_on_cruby") else { return };
    let (tree, errors) = app().emit(BuildTarget::Ruby);
    unsaved_only(&errors);
    let mut ruby = Command::new("ruby");
    ruby.arg(format!("test/controllers/{TEST}.rb")).current_dir(&*tree);
    passes(&db, ruby);
}

/// By the Makefile's own rule for this one test. The app's others are
/// `mongoid_create_find_mongo_runtime`'s, and take minutes each.
#[test]
fn ids_in_urls_and_pages_on_spinel() {
    let test = "ids_in_urls_and_pages_on_spinel";
    let Some(db) = mongo_test_db(test) else { return };
    if !mongoid_documents::spin(test) {
        return;
    }
    let (tree, errors) = app().emit(BuildTarget::Spinel);
    unsaved_only(&errors);
    let program = format!("build/test/{TEST}");
    let built = Command::new("make").arg(&program).current_dir(&*tree).output().expect("make");
    assert!(built.status.success(), "{}{}", String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr));
    let mut binary = Command::new(tree.join(&program));
    binary.current_dir(&*tree);
    passes(&db, binary);
}
