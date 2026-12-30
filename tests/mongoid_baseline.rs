//! `fixtures/tiny-mongoid`: a scaffold whose one model is a Mongoid
//! document, and what Roundhouse makes of it today.
//!
//! Roundhouse doesn't read Mongoid models, so the fixture has errors. They
//! are listed here in full, those `roundhouse-check` prints and those left
//! after lowering, so a change that supports part of Mongoid
//! removes the lines it answers, and one that breaks a diagnostic shows.
//! A line leaves this list only with a test that runs what it was about
//! (AGENTS.md, invariant 6).

#[path = "support/mongo_probe.rs"]
mod mongo_probe;

use std::path::Path;

use roundhouse::analyze::{diagnose, Analyzer};
use roundhouse::diagnostic::Severity;
use roundhouse::ingest::ingest_app;

const ERRORS: &str = r"
app/controllers/shipments_controller.rb:27:10: error[send_dispatch_failed]: no known method `save` on Shipment
app/controllers/shipments_controller.rb:32:36: error[send_dispatch_failed]: no known method `errors` on Shipment
app/controllers/shipments_controller.rb:40:10: error[send_dispatch_failed]: no known method `update` on Shipment
app/controllers/shipments_controller.rb:45:36: error[send_dispatch_failed]: no known method `errors` on Shipment
app/controllers/shipments_controller.rb:52:5: error[send_dispatch_failed]: no known method `destroy!` on Shipment
app/controllers/shipments_controller.rb:63:19: error[send_dispatch_failed]: no known method `find` on Shipment
app/controllers/shipments_controller.rb:6:18: error[send_dispatch_failed]: no known method `all` on Shipment
app/models/shipment.rb:2:3: error[unsupported]: include not supported (all targets): Shipment includes unresolved Mongoid::Document
app/models/shipment.rb:3:3: error[unsupported]: include not supported (all targets): Shipment includes unresolved Mongoid::Timestamps
app/views/shipments/_form.html.erb:2:9: error[send_dispatch_failed]: no known method `errors` on Shipment
app/views/shipments/_form.html.erb:4:25: error[send_dispatch_failed]: no known method `errors` on Shipment
app/views/shipments/_form.html.erb:7:12: error[send_dispatch_failed]: no known method `errors` on Shipment
app/views/shipments/_shipment.html.erb:14:9: error[send_dispatch_failed]: no known method `weight_tons` on Shipment
app/views/shipments/_shipment.html.erb:19:9: error[send_dispatch_failed]: no known method `hazardous` on Shipment
app/views/shipments/_shipment.html.erb:24:9: error[send_dispatch_failed]: no known method `rate` on Shipment
app/views/shipments/_shipment.html.erb:9:9: error[send_dispatch_failed]: no known method `cargo` on Shipment
app/views/shipments/edit.html.erb:10:37: error[ivar_unresolved]: @shipment has no known type
app/views/shipments/edit.html.erb:5:30: error[ivar_unresolved]: @shipment has no known type
app/views/shipments/index.html.erb:8:6: error[ivar_unresolved]: @shipments has no known type
app/views/shipments/index.json.jbuilder:1:13: error[ivar_unresolved]: @shipments has no known type
";

#[test]
fn the_fixtures_errors_are_the_ones_listed() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/tiny-mongoid");
    // Lowering rewrites some calls the check reports, so it is asked before and after.
    let mut checked = ingest_app(&fixture).expect("ingest fixtures/tiny-mongoid");
    Analyzer::for_source(&checked).analyze(&mut checked);
    let mut app = ingest_app(&fixture).expect("ingest fixtures/tiny-mongoid");
    let lowering = roundhouse::session::analyze_and_lower(&mut app);
    let root = format!("{}/", fixture.display());
    let mut errors: Vec<String> = diagnose(&checked)
        .iter()
        .chain(&diagnose(&app))
        .chain(&lowering)
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.render(&app.sources).replace(&root, ""))
        .collect();
    errors.sort();
    errors.dedup();
    let found = errors.join("\n");
    assert_eq!(found, ERRORS.trim(), "\nfound:\n{found}\n");
}

/// The server CI provides answers, with the gem the probe asks for.
#[test]
fn the_probes_server_answers() {
    let Some(db) = mongo_probe::mongo_test_db("the_probes_server_answers") else { return };
    let script = "require 'mongo'; Mongo::Logger.logger.level = Logger::FATAL
        client = Mongo::Client.new(ARGV[0], database: ARGV[1])
        client[:probe].insert_one(_id: 1)
        puts client[:probe].count_documents
        client.database.drop";
    let out =
        std::process::Command::new("ruby").args(["-e", script, &db.url, &db.database]).output().expect("ruby");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "1\n", "stderr={}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn database_names_are_unique_and_fit() {
    let long = "a_test_with_a_name_much_longer_than_a_mongodb_database_name_may_be_in_full";
    let (one, two) = (mongo_probe::database_name(long), mongo_probe::database_name(long));
    assert_ne!(one, two);
    assert!(one.len() <= 63 && one.starts_with("rh_a_test"), "{one}");
}
