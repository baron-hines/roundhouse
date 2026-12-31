//! `config/mongoid.yml`, read when Roundhouse builds the app: the default
//! client of each environment, as Mongoid 9 reads it
//! (`Mongoid::Config::Environment.load_yaml` and
//! `Mongoid::Clients::Validators`).
//!
//! A client is a `uri:`, or `hosts:` with a `database:`. A value may be
//! text around the ERB the corpus writes: `ENV["NAME"]`,
//! `ENV.fetch("NAME")`, `ENV.fetch("NAME", "default")` or
//! `{ "default" }`, `ENV["NAME"] || "default"`, and `Rails.env`. The
//! variables are read when the emitted app boots
//! ([`MongoidClient`]), so a tree carries no address of its own beyond
//! what the file writes out.
//!
//! Every other setting is refused by its name, and its client left out: a
//! dropped option would be a connection that is not the one the file asks
//! for. The options allowed are those of the file `rails generate
//! mongoid:config` writes: a `read:` preference of `primary`, which is the
//! driver's own, and `max_pool_size:` beside `hosts:`.
//!
//! No message quotes a value: a URI may hold a password.

use serde_yaml_ng::{Mapping, Value};

use super::cable_yml::{erb_index, mark_erb, marker};
use super::database_yml::{apply_merges_deep, control_tag, key_offset};
use super::util::{constant_path_of, string_value};
use crate::app::{MongoidClient, MongoidConfig, MongoidRefusal, MongoidServer, RedisSetting};
use crate::span::{FileId, Span};

/// The file as `text`, with refusals located in `file`.
pub(crate) fn parse(text: &str, file: FileId) -> MongoidConfig {
    let mut out = MongoidConfig::default();
    let at = |offset: usize, len: usize| Span { file, start: offset as u32, end: (offset + len) as u32 };
    let whole = |detail: &str| MongoidRefusal { span: at(0, 0), detail: format!("config/mongoid.yml {detail}") };
    // Setup that changes no YAML is let through by `control_tag`; a value that uses what it set is refused as one.
    if let Some(start) = control_tag(text) {
        let detail = "config/mongoid.yml runs ERB control flow (`<% ... %>`), which can change which clients there are";
        out.refusals.push(MongoidRefusal { span: at(start, 2), detail: detail.to_string() });
        return out;
    }
    // What `mark_erb` would drop: a tag with no end, and `<%%`, which ERB writes as `<%`.
    if text.contains("<%%") || text.rfind("<%") > text.rfind("%>") {
        out.refusals.push(whole("has an ERB tag that is escaped or has no end"));
        return out;
    }
    let (yaml, tags) = mark_erb(text);
    // Not the parser's message, which may quote the line.
    let Ok(mut doc) = serde_yaml_ng::from_str::<Value>(&yaml) else {
        out.refusals.push(whole("is not YAML once its ERB is set aside"));
        return out;
    };
    if apply_merges_deep(&mut doc).is_err() {
        out.refusals.push(whole("has a merge key that does not apply"));
        return out;
    }
    let Value::Mapping(environments) = doc else {
        out.refusals.push(whole("names no environment"));
        return out;
    };
    for (env, section) in environments {
        let env = match env {
            Value::String(env) if plain(&env) => env,
            _ => {
                out.refusals.push(whole("computes the name of an environment, or gives one that is not a plain name"));
                continue;
            }
        };
        // `defaults: &defaults`, which holds what others merge. An environment Rails has by name is one all the same.
        let named = matches!(env.as_str(), "development" | "test" | "production");
        if !named && section.get("clients").is_none() {
            continue;
        }
        let mut refused = Vec::new();
        let server = client(&section, &Reader { env: &env, tags: &tags }, &mut refused);
        let span = at(key_offset(text, &env, 0, true).unwrap_or(0), env.len());
        // As one, since of two errors at one place only the first is reported.
        if !refused.is_empty() {
            out.refusals.push(MongoidRefusal { span, detail: format!("`{env}` in config/mongoid.yml: {}", refused.join("; ")) });
        }
        out.clients.extend(server.map(|server| MongoidClient { env, server }));
    }
    out
}

/// The server of an environment's default client, or why there is none.
fn client(section: &Value, reader: &Reader<'_>, refused: &mut Vec<String>) -> Option<MongoidServer> {
    let before = refused.len();
    let Value::Mapping(section) = section else {
        refused.push("it has no `clients`".to_string());
        return None;
    };
    for (key, value) in section {
        match name(key).as_str() {
            "clients" => {}
            // Mongoid's own options and the driver's global ones.
            group @ ("options" | "driver_options") => refuse_keys(group, value, refused),
            other => refused.push(format!("`{other}` is not supported")),
        }
    }
    let Some(Value::Mapping(clients)) = section.get("clients") else {
        refused.push("it has no `clients`".to_string());
        return None;
    };
    for (key, _) in clients.iter().filter(|(key, _)| name(key) != "default") {
        refused.push(format!("`clients.{}`: only the default client is supported", name(key)));
    }
    let Some(Value::Mapping(default)) = clients.get("default") else {
        refused.push("it has no `clients.default`".to_string());
        return None;
    };
    let mut max_pool_size = None;
    for (key, value) in default {
        match name(key).as_str() {
            "uri" | "hosts" | "database" => {}
            "options" => max_pool_size = options(value, default.get("uri").is_some(), refused),
            other => refused.push(format!("`clients.default.{other}` is not supported")),
        }
    }
    let server = server(default, reader, max_pool_size, refused);
    if refused.len() > before { None } else { server }
}

fn server(default: &Mapping, reader: &Reader<'_>, max_pool_size: Option<u32>, refused: &mut Vec<String>) -> Option<MongoidServer> {
    // An empty value is none, as Mongoid's validators read it.
    let given = |key: &str| default.get(key).filter(|value| !value.is_null());
    let mut read = |key: &str, value: &Value| {
        let read = reader.value(value);
        if read.is_none() {
            refused.push(format!("`{key}` is not read: it may be text, `ENV[\"NAME\"]`, `ENV.fetch(\"NAME\")` with or without a default, and `Rails.env`"));
        }
        read
    };
    match (given("uri"), given("database"), given("hosts")) {
        (Some(uri), None, None) => read("clients.default.uri", uri).map(MongoidServer::Uri),
        (Some(_), _, _) => {
            refused.push("`clients.default` has a `uri` beside `database` or `hosts`: Mongoid takes one or the other".to_string());
            None
        }
        (None, None, _) => {
            refused.push("`clients.default` names no database: it needs a `uri`, or `database` and `hosts`".to_string());
            None
        }
        (None, _, None) => {
            refused.push("`clients.default` names no hosts: it needs a `uri`, or `database` and `hosts`".to_string());
            None
        }
        (None, Some(database), Some(hosts)) => {
            let database = read("clients.default.database", database);
            let hosts: Option<Vec<_>> = match hosts {
                Value::Sequence(hosts) if !hosts.is_empty() => hosts.iter().map(|host| read("clients.default.hosts", host)).collect(),
                _ => {
                    refused.push("`clients.default.hosts` is not a list of hosts".to_string());
                    None
                }
            };
            let hosts = hosts?;
            // What is written out goes into a URI, where these would end the host.
            if hosts.iter().flatten().any(|part| matches!(part, RedisSetting::Literal(text) if text.contains(['/', '@', '?', '#', ',']))) {
                refused.push("`clients.default.hosts` has a host that is not a name or an address, with or without a port".to_string());
                return None;
            }
            Some(MongoidServer::Hosts { hosts, database: database?, max_pool_size })
        }
    }
}

/// `clients.default.options`, the driver's own for the client; the size its pool may grow to.
fn options(options: &Value, uri: bool, refused: &mut Vec<String>) -> Option<u32> {
    let Value::Mapping(options) = options else {
        if !options.is_null() {
            refused.push("`clients.default.options` is not a mapping".to_string());
        }
        return None;
    };
    let mut size = None;
    for (key, value) in options {
        match name(key).as_str() {
            "read" if value.as_mapping().is_some_and(|read| read.len() == 1 && read.get("mode").and_then(Value::as_str).is_some_and(|mode| mode.trim_start_matches(':') == "primary")) => {}
            "read" => refused.push("`clients.default.options.read` is supported as `mode: :primary` only".to_string()),
            "max_pool_size" if uri => refused.push("`clients.default.options.max_pool_size` is not supported beside a `uri`: write it there, as `maxPoolSize`".to_string()),
            "max_pool_size" => match value.as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0) {
                Some(n) => size = Some(n),
                None => refused.push("`clients.default.options.max_pool_size` is not a number written out".to_string()),
            },
            other => refused.push(format!("`clients.default.options.{other}` is not supported")),
        }
    }
    size
}

/// Refuses each key of a group nothing here reads, or the group itself when it is no mapping.
fn refuse_keys(group: &str, value: &Value, refused: &mut Vec<String>) {
    match value {
        Value::Null => {}
        Value::Mapping(keys) => refused.extend(keys.keys().map(|key| format!("`{group}.{}` is not supported", name(key)))),
        _ => refused.push(format!("`{group}` is not a mapping")),
    }
}

/// A key as the file writes it, or what it is when that is no plain name.
fn name(key: &Value) -> String {
    match key {
        Value::String(key) if plain(key) => key.clone(),
        _ => "(a key that is not a plain name)".to_string(),
    }
}

/// Not ERB, nor a value where a key belongs.
fn plain(key: &str) -> bool {
    erb_index(key).is_none() && key.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// One environment's values, over the file's ERB tags.
struct Reader<'a> {
    env: &'a str,
    tags: &'a [String],
}

impl Reader<'_> {
    /// The parts of a String value, in order; `None` for anything else, and for ERB that is not read.
    fn value(&self, value: &Value) -> Option<Vec<RedisSetting>> {
        let mut rest = value.as_str()?;
        let mut parts = Vec::new();
        while let Some(i) = erb_index(rest) {
            let marker = marker(i);
            let (text, after) = rest.split_once(&marker)?;
            push(&mut parts, RedisSetting::Literal(text.to_string()));
            push(&mut parts, self.tag(self.tags.get(i)?)?);
            rest = after;
        }
        push(&mut parts, RedisSetting::Literal(rest.to_string()));
        (!parts.is_empty()).then_some(parts)
    }

    fn tag(&self, ruby: &str) -> Option<RedisSetting> {
        let parsed = ruby_prism::parse(ruby.as_bytes());
        if parsed.errors().next().is_some() {
            return None;
        }
        let root = parsed.node();
        let statements = root.as_program_node()?.statements().body();
        self.setting(&statements.iter().next().filter(|_| statements.len() == 1)?)
    }

    fn setting(&self, node: &ruby_prism::Node<'_>) -> Option<RedisSetting> {
        if let Some(text) = self.text(node) {
            return Some(RedisSetting::Literal(text));
        }
        // `ENV["NAME"] || "default"` is what `ENV.fetch("NAME", "default")` is.
        if let Some(or) = node.as_or_node() {
            let RedisSetting::Env(name) = self.setting(&or.left())? else { return None };
            return Some(RedisSetting::EnvFetch { name, default: Some(self.text(&or.right())?) });
        }
        let call = node.as_call_node()?;
        if constant_path_of(&call.receiver()?)? != ["ENV"] {
            return None;
        }
        let arguments: Vec<_> = call.arguments().map(|a| a.arguments().iter().collect()).unwrap_or_default();
        let name = string_value(arguments.first()?)?;
        match (call.name().as_slice(), arguments.len(), call.block()) {
            (b"[]", 1, None) => Some(RedisSetting::Env(name)),
            (b"fetch", 1, None) => Some(RedisSetting::EnvFetch { name, default: None }),
            (b"fetch", 2, None) => Some(RedisSetting::EnvFetch { name, default: Some(self.text(&arguments[1])?) }),
            (b"fetch", 1, Some(block)) => {
                let block = block.as_block_node()?;
                let body = block.body()?.as_statements_node()?.body();
                let default = self.text(&body.iter().next().filter(|_| body.len() == 1)?)?;
                Some(RedisSetting::EnvFetch { name, default: Some(default) })
            }
            _ => None,
        }
    }

    /// Text known when the app is built: a String, `Rails.env`, or one written into the other.
    fn text(&self, node: &ruby_prism::Node<'_>) -> Option<String> {
        if let Some(text) = string_value(node) {
            return Some(text);
        }
        if let Some(joined) = node.as_interpolated_string_node() {
            return joined
                .parts()
                .iter()
                .map(|part| match part.as_embedded_statements_node() {
                    Some(embedded) => {
                        let body = embedded.statements()?.body();
                        self.text(&body.iter().next().filter(|_| body.len() == 1)?)
                    }
                    None => string_value(&part),
                })
                .collect();
        }
        let call = node.as_call_node()?;
        let env = call.name().as_slice() == b"env" && call.arguments().is_none() && constant_path_of(&call.receiver()?)? == ["Rails"];
        env.then(|| self.env.to_string())
    }
}

/// Adds a part, joined to the text before it when both are text.
fn push(parts: &mut Vec<RedisSetting>, part: RedisSetting) {
    match (parts.last_mut(), part) {
        (_, RedisSetting::Literal(text)) if text.is_empty() => {}
        (Some(RedisSetting::Literal(before)), RedisSetting::Literal(text)) => before.push_str(&text),
        (_, part) => parts.push(part),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> MongoidConfig {
        parse(text, FileId(1))
    }

    fn literal(text: &str) -> RedisSetting {
        RedisSetting::Literal(text.to_string())
    }

    fn uri(parts: Vec<RedisSetting>) -> MongoidServer {
        MongoidServer::Uri(parts)
    }

    /// The one refusal of a file that has one.
    fn refusal(text: &str) -> String {
        let read = read(text);
        assert_eq!(read.refusals.len(), 1, "{:?}", read.refusals);
        read.refusals[0].detail.clone()
    }

    fn default_client(settings: &str) -> String {
        format!("production:\n  clients:\n    default:\n{settings}")
    }

    #[test]
    fn a_uri_keeps_the_variable_it_reads() {
        let fetch = |default: Option<&str>| RedisSetting::EnvFetch { name: "MONGODB_URI".to_string(), default: default.map(str::to_string) };
        for (written, parts) in [
            ("mongodb://db:27017/app", vec![literal("mongodb://db:27017/app")]),
            ("<%= ENV['MONGODB_URI'] %>", vec![RedisSetting::Env("MONGODB_URI".to_string())]),
            ("<%= ENV.fetch('MONGODB_URI') %>", vec![fetch(None)]),
            ("<%= ENV.fetch(\"MONGODB_URI\", \"mongodb://db/app\") %>", vec![fetch(Some("mongodb://db/app"))]),
            ("<%= ENV.fetch(\"MONGODB_URI\") { \"mongodb://db/app\" } %>", vec![fetch(Some("mongodb://db/app"))]),
            ("<%= ENV['MONGODB_URI'] || 'mongodb://db/app' %>", vec![fetch(Some("mongodb://db/app"))]),
            ("<%= ENV.fetch('MONGODB_URI', \"mongodb://db/app_#{Rails.env}\") %>", vec![fetch(Some("mongodb://db/app_production"))]),
            (
                "mongodb://<%= ENV['MONGO_HOST'] %>/app_<%= Rails.env %>",
                vec![literal("mongodb://"), RedisSetting::Env("MONGO_HOST".to_string()), literal("/app_production")],
            ),
        ] {
            let read = read(&default_client(&format!("      uri: {written}\n")));
            assert_eq!(read.refusals, [], "{written}");
            assert_eq!(read.clients, [MongoidClient { env: "production".to_string(), server: uri(parts) }], "{written}");
        }
    }

    /// `rails generate mongoid:config`'s file, its comments left out.
    #[test]
    fn the_generated_file_is_read() {
        let read = read(concat!(
            "development:\n  clients:\n    default:\n      database: app_development\n      hosts:\n        - localhost:27017\n      options:\n",
            "  options:\n  driver_options:\n",
            "test:\n  clients:\n    default:\n      database: app_test\n      hosts:\n        - localhost:27017\n",
            "      options:\n        read:\n          mode: :primary\n        max_pool_size: 1\n",
        ));
        assert_eq!(read.refusals, []);
        let client = |env: &str, max_pool_size| MongoidClient {
            env: env.to_string(),
            server: MongoidServer::Hosts {
                hosts: vec![vec![literal("localhost:27017")]],
                database: vec![literal(&format!("app_{env}"))],
                max_pool_size,
            },
        };
        assert_eq!(read.clients, [client("development", None), client("test", Some(1))]);
    }

    #[test]
    fn environments_share_what_they_merge() {
        let read = read(concat!(
            "defaults: &defaults\n  clients: &clients\n    default: &default\n      hosts: [a, b]\n      database: shared\n",
            "blank: &blank\n  options:\n",
            "production:\n  <<: *defaults\n",
            "staging:\n  clients:\n    default:\n      <<: *default\n      database: staging\n",
        ));
        assert_eq!(read.refusals, []);
        let databases: Vec<_> = read
            .clients
            .iter()
            .map(|c| match &c.server {
                MongoidServer::Hosts { hosts, database, .. } => (c.env.as_str(), hosts.len(), database.clone()),
                MongoidServer::Uri(_) => panic!("{c:?}"),
            })
            .collect();
        let shared = |env| (env, 2, vec![literal("shared")]);
        assert_eq!(databases, [shared("defaults"), shared("production"), ("staging", 2, vec![literal("staging")])]);
    }

    /// Each by the name it has in the file, and with no client left that would connect without it.
    #[test]
    fn a_setting_that_is_not_read_is_refused_by_name() {
        let client = |settings: &str| default_client(&format!("      uri: mongodb://db/app\n{settings}"));
        let hosts = |settings: &str| default_client(&format!("      hosts: [db]\n      database: app\n{settings}"));
        let section = |settings: &str| format!("{}{settings}", client(""));
        for (text, named) in [
            (client("      options:\n        ssl: true\n"), "`clients.default.options.ssl`"),
            (client("      options:\n        read:\n          mode: :secondary\n"), "`clients.default.options.read`"),
            (client("      options:\n        read:\n          mode: :primary\n          tag_sets: []\n"), "`clients.default.options.read`"),
            (client("      options:\n        max_pool_size: 5\n"), "`clients.default.options.max_pool_size`"),
            (client("      options: fast\n"), "`clients.default.options`"),
            (hosts("      options:\n        max_pool_size: <%= ENV['POOL'] %>\n"), "`clients.default.options.max_pool_size`"),
            (hosts("      options:\n        user: admin\n"), "`clients.default.options.user`"),
            (client("      username: admin\n"), "`clients.default.username`"),
            (section("    reports:\n      uri: mongodb://db/reports\n"), "`clients.reports`"),
            (section("  options:\n    raise_not_found_error: false\n"), "`options.raise_not_found_error`"),
            (section("  driver_options:\n    broken_view_aggregate: true\n"), "`driver_options.broken_view_aggregate`"),
            (section("  sessions:\n    default: {}\n"), "`sessions`"),
            (client("      database: app\n"), "`uri` beside `database`"),
            (default_client("      hosts: [db]\n"), "names no database"),
            (default_client("      database: app\n"), "names no hosts"),
            (default_client("      hosts: db:27017\n      database: app\n"), "`clients.default.hosts`"),
            (default_client("      hosts: [\"u:p@db\"]\n      database: app\n"), "`clients.default.hosts`"),
            (default_client("      hosts: [db]\n      database: 1\n"), "`clients.default.database`"),
            (default_client("      uri: <%= Rails.application.credentials.mongo %>\n"), "`clients.default.uri`"),
            (default_client("      uri: <%= ENV.fetch('A', ENV['B']) %>\n"), "`clients.default.uri`"),
            (default_client("      uri: <%= ENV.fetch('A', \"x#{port}\") %>\n"), "`clients.default.uri`"),
            ("production:\n  clients:\n    reports:\n      uri: mongodb://db/reports\n".to_string(), "`clients.reports`"),
            ("production:\n  options:\n".to_string(), "it has no `clients`"),
            ("production:\n".to_string(), "it has no `clients`"),
            ("<% if true %>\nproduction:\n<% end %>\n".to_string(), "ERB control flow"),
            ("<%= Rails.env %>:\n  clients:\n".to_string(), "the name of an environment"),
            (default_client("      uri: <%= ENV['A']\n"), "has no end"),
            (default_client("      uri: <%% ENV['A'] %>\n"), "is escaped"),
            ("production: [\n".to_string(), "is not YAML"),
            (String::new(), "names no environment"),
        ] {
            let read = read(&text);
            assert!(read.refusals.iter().any(|r| r.detail.contains(named)), "{named}: {:?}\n{text}", read.refusals);
            assert_eq!(read.clients, [], "{text}");
        }
    }

    /// One refused environment leaves the others.
    #[test]
    fn a_refusal_is_its_own_environments() {
        let read = read(concat!(
            "development:\n  clients:\n    default:\n      uri: mongodb://db/dev\n",
            "production:\n  clients:\n    default:\n      uri: mongodb://db/app\n      options:\n        ssl: true\n",
        ));
        assert_eq!(read.clients.iter().map(|c| c.env.as_str()).collect::<Vec<_>>(), ["development"]);
        assert_eq!(read.refusals.len(), 1);
        assert!(read.refusals[0].detail.starts_with("`production` in config/mongoid.yml: "));
        assert_eq!((read.refusals[0].span.file, read.refusals[0].span.start), (FileId(1), 65));
    }

    #[test]
    fn no_refusal_quotes_a_value() {
        for text in [
            default_client("      uri: mongodb://admin:s3cret@db/app\n      database: app\n"),
            default_client("      uri: mongodb://admin:<%= s3cret %>@db/app\n"),
            default_client("      uri: <%= 's3cret' + x %>\n"),
            default_client("      hosts: [\"admin:s3cret@db\"]\n      database: app\n"),
            default_client("      uri: mongodb://db/app\n      options:\n        password: s3cret\n"),
            "production:\n  uri: mongodb://admin:s3cret@db/app\n  - x\n".to_string(),
        ] {
            let said = refusal(&text);
            assert!(!said.contains("s3cret"), "{said}");
        }
    }
}
