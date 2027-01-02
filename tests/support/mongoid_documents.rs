//! What the tests that run emitted Mongoid documents share: the models, the
//! recordings of `tests/mongoid_oracle/` they are compared with, and a run of
//! one program on CRuby with the `mongo` gem or compiled with spinel-mongo.
//!
//! With ROUNDHOUSE_MONGOID_JRUBY set, the runs on CRuby are of the jruby tree, on the `jruby` in PATH, which needs the
//! gem too. CI has none.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use roundhouse::project::BuildTarget;

use super::{emit_and_run, mongo_probe};

pub const CASTS: &str = include_str!("../mongoid_oracle/casts.expected");
pub const WRITES: &str = include_str!("../mongoid_oracle/writes.expected");

/// The recorded types, with the model that has a field `v` of each.
pub const TYPES: [(&str, &str); 11] = [
    ("String", "TextCast"),
    ("Integer", "WholeCast"),
    ("Float", "DecimalCast"),
    ("BigDecimal", "ExactCast"),
    ("Mongoid::Boolean", "FlagCast"),
    ("Time", "MomentCast"),
    ("DateTime", "StampCast"),
    ("Date", "DayCast"),
    ("BSON::ObjectId", "RefCast"),
    ("Array", "ListCast"),
    ("Hash", "TableCast"),
];

/// 2**63, which Spinel has no Integer for: a program with it doesn't compile there.
pub const TOO_BIG: &str = "9223372036854775808";
/// Where Spinel can't give what Mongoid does, for the same reason. It raises, so no wrong number is stored.
pub const SPINEL_RAISES: [(&str, &str); 1] = [("Integer", "1.0e+20")];

/// flatcar's `Oracle::Wagon`.
pub const WAGON: &str = r#"class Wagon
  include Mongoid::Document
  include Mongoid::Timestamps
  field :name, type: String
  field :tons, type: Integer
  field :state, type: String, default: "empty"
  field :axles, type: Integer, default: -> { 2 + 2 }
  field :rt, as: :rate, type: Float
  field :sealed, type: Mongoid::Boolean
  field :due, type: Time
end
"#;

/// The recorded steps of `writes.expected`, each by its name there, without the save.
pub const STEPS: [(&str, &str); 16] = [
    ("new with nothing", "Wagon.new"),
    ("new, in the declared order", "Wagon.new(name: \"a\", tons: 1, state: \"full\", axles: 6, rate: 1.5, sealed: true)"),
    ("new, in another order", "Wagon.new(rate: 1.5, tons: 1, name: \"a\")"),
    ("assigned after new", "w = Wagon.new(tons: 1); w.name = \"a\"; w"),
    ("a default assigned in new", "Wagon.new(axles: 6, name: \"a\")"),
    ("a default assigned after new", "w = Wagon.new(name: \"a\"); w.state = \"full\"; w.tons = 1; w"),
    ("assigned twice", "w = Wagon.new(name: \"a\", tons: 1); w.name = \"b\"; w"),
    ("attributes= after new", "w = Wagon.new(name: \"a\"); w.attributes = { sealed: false, tons: 1 }; w"),
    ("by the stored name", "Wagon.new(rt: 1.5, name: \"a\")"),
    ("string keys", "Wagon.new(\"tons\" => 1, \"name\" => \"a\")"),
    ("nil in new", "Wagon.new(name: nil, tons: 1, state: nil)"),
    ("nil after new", "w = Wagon.new(tons: 1); w.name = nil; w"),
    ("a blank that casts to nil", "Wagon.new(name: \"\", tons: \"\", rate: \"\", sealed: \"\", due: \"\")"),
    ("a timestamp given", "Wagon.new(created_at: Time.utc(2026, 1, 2), name: \"a\")"),
    ("_id given last", "Wagon.new(name: \"a\", _id: BSON::ObjectId.from_string(HEX))"),
    ("an unknown field", "Wagon.new(name: \"a\", nope: 1)"),
];

/// The recording script's own `ruby` and `stored`, which wrote what is compared.
pub const HELPERS: &str = r##"HEX = "64b7f0c2a1d3e4f5a6b7c8d9"

def shown(value)
  case value
  when Time then "Time " + value.iso8601(6)
  when DateTime then "DateTime " + value.iso8601(6)
  when Date then "Date " + value.iso8601
  when BigDecimal then "BigDecimal " + value.to_s("F")
  when BSON::ObjectId then "ObjectId " + value.to_s
  when BSON::Timestamp then "Timestamp " + value.seconds.to_s
  when Array then "[" + value.map { |v| shown(v) }.join(", ") + "]"
  when Hash then "{" + value.map { |k, v| k.inspect + " => " + shown(v) }.join(", ") + "}"
  else value.inspect
  end
end

def stored(value, key = "")
  case value
  when Hash then "{" + value.map { |k, v| k.to_s + ": " + stored(v, k.to_s) }.join(", ") + "}"
  when Array then "[" + value.map { |v| stored(v) }.join(", ") + "]"
  when String then "string " + value.inspect
  when Integer then value.bit_length > 63 ? "(past int64)" : (value.bit_length < 32 ? "int32 " : "int64 ") + value.to_s
  when Float then "double " + value.to_s
  when BSON::Decimal128 then "decimal " + value.to_s
  when true, false then "bool " + value.to_s
  when nil then "null"
  # BSON has milliseconds.
  when Time then "date " + value.strftime("%Y-%m-%dT%H:%M:%S.%3N") + (value.utc? ? "000Z" : " not in UTC")
  when BSON::ObjectId then "objectId " + (key == "_id" && value.to_s != HEX ? "<id>" : value.to_s)
  when Symbol then "symbol " + value.inspect
  else value.class.to_s + " " + value.inspect
  end
end

def attempt
  yield
rescue StandardError => e
  "raises " + e.class.to_s
end
"##;

/// The tiny-mongoid fixture as it is.
pub fn tiny_mongoid() -> emit_and_run::Overlay {
    fn add(mut app: emit_and_run::Overlay, root: &Path, dir: &Path) -> emit_and_run::Overlay {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir).expect("read the fixture").map(|e| e.unwrap().path()).collect();
        paths.sort();
        for path in paths {
            app = if path.is_dir() {
                add(app, root, &path)
            } else {
                let relative = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                app.write_bytes(&relative, &std::fs::read(&path).unwrap())
            };
        }
        app
    }
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/tiny-mongoid");
    add(emit_and_run::empty_app(), &fixture, &fixture)
}

/// It with the models above.
pub fn documents_app() -> emit_and_run::Overlay {
    let mut app = tiny_mongoid();
    for (ty, model) in TYPES {
        let source = format!("class {model}\n  include Mongoid::Document\n  field :v, type: {ty}\nend\n");
        app = app.write(&format!("app/models/{}.rb", model.replace("Cast", "_cast").to_lowercase()), &source);
    }
    app.write("app/models/wagon.rb", WAGON)
}

/// The app's errors are the ones every document model has; an app with no model has none.
pub fn unsaved_only(errors: &[String]) {
    let other: Vec<&String> = errors.iter().filter(|e| !e.contains("stored and queried by the ruby, jruby and spinel targets alone")).collect();
    assert!(other.is_empty(), "{other:#?}");
}

/// What `program` prints in the ruby tree `app` emits; none where this Ruby lacks a gem.
pub fn on_cruby(test: &str, app: emit_and_run::Overlay, program: &str) -> Option<String> {
    on_cruby_in(test, app, program, &[("RAILS_ENV", "test")])
}

/// The interpreter of the runs on CRuby, and the target it runs.
fn interpreter() -> (&'static str, BuildTarget) {
    if std::env::var_os("ROUNDHOUSE_MONGOID_JRUBY").is_some() { ("jruby", BuildTarget::Jruby) } else { ("ruby", BuildTarget::Ruby) }
}

pub fn on_jruby() -> bool {
    interpreter().1 == BuildTarget::Jruby
}

/// What a recorded line is on the Ruby the runs are on. The recordings are of CRuby, and Mongoid 9.1.1 itself answers
/// these otherwise on JRuby, whose `Float("5.")` raises, whose Float#inspect has no exponent for them, and whose driver
/// names the encoding error.
pub fn on_this_ruby(what: &str, recorded: String) -> String {
    if !on_jruby() {
        return recorded;
    }
    match what {
        "Integer \"5.\"" | "Float \"5.\"" | "BigDecimal \"5.\"" if recorded.starts_with('{') => "{_id: objectId <id>, v: null} nil".into(),
        "Integer \"5.\"" | "Float \"5.\"" | "BigDecimal \"5.\"" => "nil | null".into(),
        _ if what.starts_with("Float 9") => {
            let (stored, read) = recorded.rsplit_once("} ").map_or(("", recorded.as_str()), |(_, read)| (&recorded[..recorded.len() - read.len()], read));
            stored.to_string() + &read.replace("9.007199254740992e+15", "9007199254740992.0").replace("9.223372036854776e+18", "9223372036854776000.0")
        }
        _ => recorded.replace("raises EncodingError", "raises Encoding::InvalidByteSequenceError"),
    }
}

/// Whether this Ruby has the driver.
pub fn mongo_gem(test: &str) -> bool {
    let gem = Command::new(interpreter().0).args(["-e", "require 'mongo'"]).output();
    let found = gem.is_ok_and(|out| out.status.success());
    if !found {
        missing(test, "this Ruby can't require the mongo gem");
    }
    found
}

pub fn on_cruby_in(test: &str, app: emit_and_run::Overlay, program: &str, env: &[(&str, &str)]) -> Option<String> {
    if !mongo_gem(test) {
        return None;
    }
    let (ruby, target) = interpreter();
    let (tree, errors) = app.emit(target);
    unsaved_only(&errors);
    std::fs::write(tree.join("contract.rb"), program).expect("write contract.rb");
    let ran = Command::new(ruby).arg("contract.rb").env("TZ", "UTC").envs(env.iter().copied()).current_dir(&*tree).output();
    Some(printed("ruby contract.rb", &ran.expect("ruby")))
}

/// What it prints compiled by Spinel, in the tree of that target; none without Spinel or the driver.
pub fn on_spinel(test: &str, app: emit_and_run::Overlay, program: &str) -> Option<String> {
    let compiler = std::env::var("SPINEL").unwrap_or_else(|_| "spinel".into());
    if !Command::new(&compiler).arg("--version").output().is_ok_and(|out| out.status.success()) {
        missing(test, &format!("{compiler} can't be run"));
        return None;
    }
    let (tree, errors) = app.emit(BuildTarget::Spinel);
    unsaved_only(&errors);
    let driver = spinel_mongo(test, &tree)?;
    // What `has_secure_password` hashes with, by the release its spin.toml names.
    let bcrypt = checkout(&tree, "spinel-bcrypt", "https://github.com/roundhouse-rb/spinel-bcrypt", "v0.1.1");
    let objects = ["crypt_blowfish", "sp_bcrypt"].map(|name| {
        let cc = Command::new("cc").args(["-O2", "-c", &format!("{name}.c")]).current_dir(&bcrypt).output().expect("cc");
        assert!(cc.status.success(), "{name}.c: {}", String::from_utf8_lossy(&cc.stderr));
        bcrypt.join(format!("{name}.o"))
    });
    std::fs::write(tree.join("contract.rb"), program).expect("write contract.rb");
    let compiled = Command::new(&compiler)
        .arg("-I")
        .arg(&driver)
        .arg("-I")
        .arg(&bcrypt)
        .args(objects.iter().flat_map(|object| ["--link".as_ref(), object.as_os_str()]))
        .args(["--rbs", ".", "contract.rb", "-o", "contract"])
        .current_dir(&*tree)
        .output()
        .expect("spawn spinel");
    printed("spinel contract.rb", &compiled);
    let ran = Command::new(tree.join("contract")).env("TZ", "UTC").env("RAILS_ENV", "test").current_dir(&*tree).output();
    Some(printed("./contract", &ran.expect("run the compiled program")))
}

/// Whether `spin` can be run.
pub fn spin(test: &str) -> bool {
    let found = Command::new("spin").arg("--help").output().is_ok_and(|out| out.status.success());
    if !found {
        missing(test, "spin can't be run");
    }
    found
}

/// What `program` prints as an executable that `spin` builds in the Spinel tree of `app`, from its own bin/ and with the
/// packages the tree's spin.toml lists.
pub fn on_spin(test: &str, app: emit_and_run::Overlay, program: &str, env: &[(&str, &str)]) -> Option<String> {
    if !spin(test) {
        return None;
    }
    let (tree, errors) = app.emit(BuildTarget::Spinel);
    unsaved_only(&errors);
    std::fs::write(tree.join("bin/contract.rb"), program).expect("write bin/contract.rb");
    printed("spin build contract", &Command::new("spin").args(["build", "contract"]).current_dir(&*tree).output().expect("spin"));
    let ran = Command::new(tree.join("build/bin/contract")).env("TZ", "UTC").envs(env.iter().copied()).current_dir(&*tree).output();
    Some(printed("build/bin/contract", &ran.expect("run the built program")))
}

pub struct Cast {
    pub ty: &'static str,
    pub input: &'static str,
    pub attribute: &'static str,
    pub stored: Option<&'static str>,
    /// What the reader answers once the document is saved and loaded, or what stopped that.
    pub read_back: &'static str,
}

impl Cast {
    /// The emitted reader's Time is a plain one, at the zone's offset, where Mongoid's is a TimeWithZone.
    pub fn expected(&self) -> String {
        let attribute = self.attribute.replace("ActiveSupport::TimeWithZone", "Time");
        match self.stored {
            Some(stored) => format!("{attribute} | {stored}"),
            None => attribute,
        }
    }
}

pub fn casts() -> Vec<Cast> {
    let (mut ty, mut out) = ("", Vec::new());
    for line in CASTS.lines() {
        if let Some(section) = line.strip_prefix("== ") {
            ty = section;
        } else if let Some((input, recorded)) = line.split_once(" -> ").filter(|(input, _)| *input != "input") {
            let mut parts = recorded.split(" | ");
            let (attribute, stored) = (parts.next().unwrap(), parts.next());
            let read_back = recorded.rsplit(" | ").next().unwrap();
            let stored = stored.filter(|s| !s.starts_with("raises"));
            out.push(Cast { ty, input, attribute, stored, read_back });
        }
    }
    out
}

/// Each step's name, and the document its insert sent.
pub fn recorded_steps() -> Vec<(&'static str, String)> {
    let section = WRITES.split("\n== ").find(|s| s.starts_with("order of an insert's fields")).expect("the section");
    let lines: Vec<&str> = section.lines().skip(2).filter(|l| !l.is_empty()).collect();
    let mut out: Vec<(&str, String)> = Vec::new();
    for line in lines {
        if let Some(insert) = line.strip_prefix("  insert ") {
            out.last_mut().expect("a step").1 = insert.to_string();
        } else {
            let (name, raised) = line.split_once(':').expect("a step's name");
            out.push((name, raised.trim().to_string()));
        }
    }
    out
}

/// A recorded input as Ruby: `inspect` wrote it, but for the classes it named.
pub fn literal(input: &str) -> String {
    const NAMED: [&str; 7] = ["ActiveSupport::TimeWithZone ", "DateTime ", "Time ", "Date ", "BigDecimal ", "ObjectId ", "NaN"];
    if let Some(name) = NAMED.iter().find(|name| input.starts_with(**name)) {
        let rest = &input[name.len()..];
        let end = rest.find([',', ']', '}']).unwrap_or(rest.len());
        let (text, after) = rest.split_at(end);
        let value = match name.trim_end() {
            "NaN" => "0.0 / 0.0".to_string(),
            "BigDecimal" => format!("BigDecimal({text:?})"),
            "ObjectId" => format!("BSON::ObjectId.from_string({text:?})"),
            "Date" => format!("Date.iso8601({text:?})"),
            class => moment(class, text),
        };
        return value + &literal(after);
    }
    if input == "Infinity" {
        return "1.0 / 0.0".to_string();
    }
    if let Some(quoted) = input.strip_prefix('"') {
        let end = quoted.find('"').expect("a closing quote") + 1;
        return format!("\"{}{}", &quoted[..end], literal(&quoted[end..]));
    }
    let mut chars = input.chars();
    chars.next().map_or_else(String::new, |c| c.to_string() + &literal(chars.as_str()))
}

/// `2026-12-30T10:20:30.500000+02:00`
fn moment(class: &str, text: &str) -> String {
    let part = |from: usize, to: usize| text[from..to].trim_start_matches('0').parse::<i64>().unwrap_or(0);
    let (date, time) = ((part(0, 4), part(5, 7), part(8, 10)), (part(11, 13), part(14, 16)));
    let micros = part(17, 19) * 1_000_000 + part(20, 26);
    let zone = if &text[26..] == "Z" { "+00:00" } else { &text[26..] };
    let at = format!("{}, {}, {}, {}, {}", date.0, date.1, date.2, time.0, time.1);
    match class {
        "DateTime" => format!("DateTime.new({at}, Rational({micros}, 1000000), {zone:?})"),
        _ if zone == "+00:00" => format!("Time.utc({at}, {}, {})", micros / 1_000_000, micros % 1_000_000),
        _ => format!("Time.new({at}, {}, {zone:?})", micros / 1_000_000),
    }
}

fn printed(what: &str, out: &Output) -> String {
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{what}: {}\n{stdout}{stderr}", out.status);
    stdout.into_owned()
}

/// A checkout of spinel-mongo at SPINEL_MONGO_REF, beside the emitted tree.
pub fn spinel_mongo(test: &str, tree: &Path) -> Option<PathBuf> {
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let (Some(repo), Some(version)) = (var("SPINEL_MONGO_REPO"), var("SPINEL_MONGO_REF")) else {
        missing(test, "SPINEL_MONGO_REPO and SPINEL_MONGO_REF don't name the driver");
        return None;
    };
    Some(checkout(tree, "spinel-mongo", &repo, &version))
}

fn checkout(tree: &Path, name: &str, repo: &str, version: &str) -> PathBuf {
    let dir = tree.join(name);
    let cloned = Command::new("git")
        .args(["-c", "advice.detachedHead=false", "clone", "--quiet", "--depth", "1", "--branch", version, repo])
        .arg(&dir)
        .output()
        .expect("git");
    assert!(cloned.status.success(), "clone {repo} at {version}: {}", String::from_utf8_lossy(&cloned.stderr));
    dir
}

fn missing(test: &str, what: &str) {
    let required = std::env::var(mongo_probe::REQUIRED_VAR).is_ok_and(|v| !v.is_empty());
    assert!(!required, "{test}: {} is set, but {what}", mongo_probe::REQUIRED_VAR);
    eprintln!("skipped {test}: {what}");
}
