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
//! driver's own, and `max_pool_size:` beside `hosts:`; and those for TLS that
//! both drivers have ([`TLS_FLAGS`], `ssl_ca_cert:`).
//!
//! No message quotes a value, as a URI may hold a password, nor a key that is
//! none of Mongoid's: a value set in the wrong place is one.
//!
//! [`spinel_gaps`] is what the file asks for that the Spinel tree's driver
//! would not do.

use serde_yaml_ng::{Mapping, Value};

use super::cable_yml::{erb_index, mark_erb, marker};
use super::database_yml::{control_tag, key_offset};
use super::util::{constant_path_of, string_value};
use crate::app::{MongoidClient, MongoidConfig, MongoidRefusal, MongoidServer, MongoidTlsOption, RedisSetting};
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
    let Ok(doc) = serde_yaml_ng::from_str::<Value>(&yaml) else {
        out.refusals.push(whole("is not YAML once its ERB is set aside"));
        return out;
    };
    let Some(doc) = merged(doc) else {
        out.refusals.push(whole("has a merge key that does not apply"));
        return out;
    };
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
        out.clients.extend(server.map(|(server, tls)| MongoidClient { env, span, server, tls }));
    }
    out
}

/// The value with its `<<` keys applied as Psych applies them, each where it stands: what it brings takes the place of
/// a key before it, and a key after it takes that one's. Of a list, the first has the last word. `None` for a `<<` that
/// is no mapping.
fn merged(value: Value) -> Option<Value> {
    Some(match value {
        Value::Mapping(mapping) => {
            let mut out = Mapping::new();
            for (key, value) in mapping {
                let value = merged(value)?;
                if key.as_str() != Some("<<") {
                    out.insert(key, value);
                    continue;
                }
                let sources = match value {
                    Value::Sequence(sources) => sources,
                    source => vec![source],
                };
                for source in sources.into_iter().rev() {
                    let Value::Mapping(source) = source else { return None };
                    out.extend(source);
                }
            }
            Value::Mapping(out)
        }
        Value::Sequence(items) => Value::Sequence(items.into_iter().map(merged).collect::<Option<_>>()?),
        other => other,
    })
}

/// The server of an environment's default client, or why there is none.
fn client(section: &Value, reader: &Reader<'_>, refused: &mut Vec<String>) -> Option<(MongoidServer, Vec<(String, MongoidTlsOption)>)> {
    let before = refused.len();
    let Value::Mapping(section) = section else {
        refused.push("it has no `clients`".to_string());
        return None;
    };
    for (key, value) in section {
        match key.as_str() {
            Some("clients") => {}
            // Mongoid's own options and the driver's global ones.
            Some(group @ ("options" | "driver_options")) => refuse_keys(group, value, refused),
            _ => refused.push(not_supported("", key)),
        }
    }
    let Some(Value::Mapping(clients)) = section.get("clients") else {
        refused.push("it has no `clients`".to_string());
        return None;
    };
    for (key, value) in clients.iter().filter(|(key, _)| key.as_str() != Some("default")) {
        // Its name is the app's own: it is one where what it names is a client.
        let named = key.as_str().filter(|key| plain(key) && ["uri", "hosts", "database"].iter().any(|setting| value.get(setting).is_some()));
        let client = named.map_or("`clients` has another client".to_string(), |name| format!("`clients.{name}`"));
        refused.push(format!("{client}: only the default client is supported"));
    }
    let Some(Value::Mapping(default)) = clients.get("default") else {
        refused.push("it has no `clients.default`".to_string());
        return None;
    };
    let (mut max_pool_size, mut tls) = (None, Vec::new());
    for (key, value) in default {
        match key.as_str() {
            Some("uri" | "hosts" | "database") => {}
            Some("options") => (max_pool_size, tls) = options(value, default.contains_key("uri"), reader, refused),
            _ => refused.push(not_supported("clients.default", key)),
        }
    }
    let server = server(default, reader, max_pool_size, refused);
    if refused.len() > before { None } else { server.map(|server| (server, tls)) }
}

fn server(default: &Mapping, reader: &Reader<'_>, max_pool_size: Option<u32>, refused: &mut Vec<String>) -> Option<MongoidServer> {
    // Beside a `uri`, Mongoid refuses either key, whatever its value (`MixedClientConfiguration`).
    if default.contains_key("uri") && (default.contains_key("database") || default.contains_key("hosts")) {
        refused.push("`clients.default` has a `uri` beside `database` or `hosts`: Mongoid takes one or the other".to_string());
        return None;
    }
    let empty = |value: &Value| value.is_null() || value.as_str().is_some_and(|text| text.trim().is_empty());
    if let Some(key) = ["uri", "database", "hosts"].iter().find(|key| default.get(key).is_some_and(empty)) {
        refused.push(format!("`clients.default.{key}` is empty"));
        return None;
    }
    let mut read = |key: &str, value: &Value| {
        let read = reader.value(value);
        if read.is_none() {
            refused.push(format!("`{key}` is not read: it may be text, `ENV[\"NAME\"]`, `ENV.fetch(\"NAME\")` with or without a default, and `Rails.env`"));
        }
        read
    };
    match (default.get("uri"), default.get("database"), default.get("hosts")) {
        (Some(uri), _, _) => read("clients.default.uri", uri).map(MongoidServer::Uri),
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
            // As the emitted `MongoidConfig.host` checks one with a variable in it: they go into a URI, where these end the
            // host or stand for another character.
            if hosts.iter().flatten().any(|part| matches!(part, RedisSetting::Literal(text) if text.contains(NOT_IN_A_HOST))) {
                refused.push("`clients.default.hosts` has a host that is not a name or an address, with or without a port".to_string());
                return None;
            }
            Some(MongoidServer::Hosts { hosts, database: database?, max_pool_size })
        }
    }
}

/// What a host can't have in a URI. A UNIX socket's path is one of those.
const NOT_IN_A_HOST: [char; 6] = ['/', '@', '?', '#', ',', '%'];

/// The driver's options for TLS that are on or off.
const TLS_FLAGS: [&str; 4] = ["ssl", "ssl_verify", "ssl_verify_certificate", "ssl_verify_hostname"];

/// `clients.default.options`, the driver's own for the client: the size its pool may grow to, and those for TLS.
fn options(options: &Value, uri: bool, reader: &Reader<'_>, refused: &mut Vec<String>) -> (Option<u32>, Vec<(String, MongoidTlsOption)>) {
    let Value::Mapping(options) = options else {
        if !options.is_null() {
            refused.push("`clients.default.options` is not a mapping".to_string());
        }
        return (None, Vec::new());
    };
    let (mut size, mut tls) = (None, Vec::new());
    for (key, value) in options {
        match key.as_str() {
            Some("read") if value.as_mapping().is_some_and(|read| read.len() == 1 && read.get("mode").and_then(Value::as_str).is_some_and(|mode| mode.trim_start_matches(':') == "primary")) => {}
            Some("read") => refused.push("`clients.default.options.read` is supported as `mode: :primary` only".to_string()),
            Some("max_pool_size") if uri => refused.push("`clients.default.options.max_pool_size` is not supported beside a `uri`: write it there, as `maxPoolSize`".to_string()),
            Some("max_pool_size") => match value.as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0) {
                Some(n) => size = Some(n),
                None => refused.push("`clients.default.options.max_pool_size` is not a number written out".to_string()),
            },
            Some(name) if TLS_FLAGS.contains(&name) => match value.as_bool() {
                Some(flag) => tls.push((name.to_string(), MongoidTlsOption::Flag(flag))),
                // The driver would take the text of a variable, "false" too, for true.
                None => refused.push(format!("`clients.default.options.{name}` is not true or false written out")),
            },
            Some(name @ "ssl_ca_cert") => match reader.value(value) {
                Some(path) => tls.push((name.to_string(), MongoidTlsOption::Path(path))),
                None => refused.push("`clients.default.options.ssl_ca_cert` is not read: it may be text, `ENV[\"NAME\"]`, `ENV.fetch(\"NAME\")` with or without a default, and `Rails.env`".to_string()),
            },
            _ => refused.push(not_supported("clients.default.options", key)),
        }
    }
    (size, tls)
}

/// Refuses each key of a group nothing here reads, or the group itself when it is no mapping.
fn refuse_keys(group: &str, value: &Value, refused: &mut Vec<String>) {
    match value {
        Value::Null => {}
        Value::Mapping(keys) => refused.extend(keys.keys().map(|key| not_supported(group, key))),
        _ => refused.push(format!("`{group}` is not a mapping")),
    }
}

/// The names a refusal may quote: Mongoid 9.1's own, its driver's client options and global ones, and older Mongoid's.
const SETTINGS: &str = "
    allow_bson5_decimal128 allow_duplicate_index_declarations allow_reparenting_via_nested_attributes
    allow_scopes_to_unset_default_scope allow_short_circuit_queries allow_unsafe_query_operators app_name
    around_callbacks_for_embeds async_query_executor autosave_saves_unchanged_documents background_indexing
    belongs_to_required_by_default discriminator_key duplicate_fields_exception global_executor_concurrency immutable_ids
    in_memory_regexp_time_limit include_root_in_json include_type_for_serialization isolation_level join_contexts
    legacy_persistence_context_behavior legacy_readonly log_level map_big_decimal_to_decimal128 preload_models
    prevent_multiple_calls_of_embedded_callbacks raise_not_found_error scope_overwrite_exception
    serializable_hash_with_legacy_only use_utc

    auth_mech auth_mech_properties auth_source auto_encryption_options bg_error_backtrace cleanup compressors connect
    connect_timeout database direct_connection enable_overload_retargeting heartbeat_frequency id_generator load_balanced
    local_threshold log_prefix logger max_adaptive_retries max_connecting max_idle_time max_pool_size max_read_retries
    max_write_retries min_pool_size monitoring monitoring_io password platform populator_io read read_concern
    read_retry_interval replica_set resolv_options retry_reads retry_writes scan sdam_proc server_api
    server_monitoring_mode server_selection_timeout socket_timeout srv_max_hosts srv_service_name ssl ssl_ca_cert
    ssl_ca_cert_object ssl_ca_cert_string ssl_cert ssl_cert_object ssl_cert_string ssl_key ssl_key_object
    ssl_key_pass_phrase ssl_key_string ssl_verify ssl_verify_certificate ssl_verify_hostname ssl_verify_ocsp_endpoint
    timeout_ms tracing truncate_logs user wait_queue_timeout wrapping_libraries write write_concern zlib_compression_level

    broken_view_aggregate broken_view_options validate_update_replace csfle_convert_to_ruby_types
    include_server_address_in_errors

    clients default driver_options hosts options sessions uri username
";

/// The refusal of a key in `group`, by its name when that is a setting's.
fn not_supported(group: &str, key: &Value) -> String {
    let within = |key: &str| if group.is_empty() { format!("`{key}`") } else { format!("`{group}.{key}`") };
    match key.as_str().filter(|key| SETTINGS.split_whitespace().any(|setting| setting == *key)) {
        Some(key) => format!("{} is not supported", within(key)),
        None if group.is_empty() => "it has a key that is none of Mongoid's settings".to_string(),
        None => format!("`{group}` has a key that is none of Mongoid's settings"),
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

/// The options runtime/ruby/mongoid/spinel_uri.rb lists as `list`.
fn uri_options(list: &str) -> impl Iterator<Item = &'static str> {
    const LISTS: &str = include_str!("../../runtime/ruby/mongoid/spinel_uri.rb");
    let names = LISTS.split_once(&format!("  {list} = %w[")).and_then(|(_, rest)| rest.split_once(']')).expect("a list of options").0;
    names.split_whitespace()
}

/// Whether any client asks for TLS in what the file writes out, the default beside a variable among it: then the Spinel
/// tree is built with it, and its program links libssl. What only a variable's value asks for is not seen here, so a
/// file whose whole URI is in one says `ssl: true` in the client's options.
pub(crate) fn asks_for_tls(config: &MongoidConfig) -> bool {
    config.clients.iter().any(|client| {
        if client.tls.iter().any(|(name, value)| name == "ssl" && *value == MongoidTlsOption::Flag(true)) {
            return true;
        }
        let MongoidServer::Uri(parts) = &client.server else { return false };
        let uri: String = parts
            .iter()
            .map(|part| match part {
                RedisSetting::Literal(text) | RedisSetting::EnvFetch { default: Some(text), .. } => text,
                _ => "\0",
            })
            .collect();
        let options = uri.split_once('?').map_or("", |(_, options)| options);
        uri.starts_with("mongodb+srv://")
            || options.split('&').filter_map(|option| option.split_once('=')).any(|(name, value)| {
                (name.eq_ignore_ascii_case("tls") || name.eq_ignore_ascii_case("ssl")) && !value.eq_ignore_ascii_case("false")
            })
    })
}

/// What a client asks for that the Spinel tree would not do, where the file writes it out, and whether that is only a
/// warning. The emitted `MongoidSpinelUri.check` asks the same of the whole URI when the app boots, a variable's value
/// and the default beside it among it: that default is no setting of an app that always has the variable.
pub(crate) fn spinel_gaps(config: &MongoidConfig) -> Vec<(Span, bool, String)> {
    let mut out = Vec::new();
    let tls = asks_for_tls(config);
    for client in &config.clients {
        let mut gap = |warning: bool, detail: &str| out.push((client.span, warning, format!("`{}` in config/mongoid.yml: {detail}", client.env)));
        let parts = match &client.server {
            MongoidServer::Uri(parts) => parts,
            MongoidServer::Hosts { max_pool_size, .. } => {
                if max_pool_size.is_some() {
                    gap(true, "`clients.default.options.max_pool_size` has no effect on the spinel target: each process has one connection");
                }
                continue;
            }
        };
        // No name has this in it, so an option that is not all written out is left to the boot.
        const VARIABLE: &str = "\0";
        let uri: String = parts.iter().map(|part| if let RedisSetting::Literal(text) = part { text } else { VARIABLE }).collect();
        let srv = uri.starts_with("mongodb+srv://");
        let options = uri.split_once('?').map_or("", |(_, options)| options);
        for (name, value) in options.split('&').filter_map(|option| option.split_once('=')) {
            if name.contains(VARIABLE) {
                continue;
            }
            let known = |list: &str| uri_options(list).find(|known| known.eq_ignore_ascii_case(name));
            let is = |texts: &[&str]| value.contains(VARIABLE) || texts.iter().any(|text| value.eq_ignore_ascii_case(text));
            if name.eq_ignore_ascii_case("maxPoolSize") {
                gap(true, "`maxPoolSize` in `clients.default.uri` has no effect on the spinel target: each process has one connection");
            } else if let Some(name) = known("TLS") {
                if !tls && !(matches!(name, "tls" | "ssl") && is(&["false"])) {
                    gap(false, &format!("`{name}` in `clients.default.uri` is for TLS, which the client doesn't ask for: `ssl: true` in its options does"));
                }
            } else if let Some(name) = known("SRV") {
                if !srv {
                    gap(false, &format!("`{name}` in `clients.default.uri` is for a mongodb+srv:// URI"));
                }
            } else if let Some(name) = known("SKIPPED") {
                if !(name == "readPreference" && is(&["primary"])) {
                    gap(false, &format!("`{name}` in `clients.default.uri` is not supported on the spinel target, whose driver would skip it"));
                }
            } else if let Some(name) = known("ACTED_ON") {
                let kept = match name {
                    "authMechanism" => is(&["SCRAM-SHA-1", "SCRAM-SHA-256"]),
                    "loadBalanced" => is(&["false"]),
                    _ => true,
                };
                if !kept {
                    gap(false, &format!("the `{name}` that `clients.default.uri` has is not supported on the spinel target"));
                }
            } else {
                gap(false, "`clients.default.uri` has an option that is none of the driver's: check its name, and that the password is percent-encoded");
            }
        }
    }
    out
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
            assert_eq!(read.clients.into_iter().map(|c| (c.env, c.server)).collect::<Vec<_>>(), [("production".to_string(), uri(parts))], "{written}");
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
        let client = |env: &str, max_pool_size| {
            let (hosts, database) = (vec![vec![literal("localhost:27017")]], vec![literal(&format!("app_{env}"))]);
            (env.to_string(), MongoidServer::Hosts { hosts, database, max_pool_size })
        };
        let clients: Vec<_> = read.clients.into_iter().map(|c| (c.env, c.server)).collect();
        assert_eq!(clients, [client("development", None), client("test", Some(1))]);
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

    /// As Psych reads each, which Mongoid 9.1.1 connected by.
    #[test]
    fn a_merge_applies_where_it_stands() {
        let database = |default: &str| {
            let sources = "a: &a\n  hosts: [a]\n  database: a\nb: &b\n  database: b\n";
            let read = read(&format!("{sources}{}", default_client(default)));
            assert_eq!(read.refusals, [], "{default}");
            match &read.clients[0].server {
                MongoidServer::Hosts { database, .. } => database.clone(),
                MongoidServer::Uri(_) => panic!("{default}"),
            }
        };
        assert_eq!(database("      <<: *a\n      database: own\n"), [literal("own")]);
        assert_eq!(database("      database: own\n      <<: *a\n"), [literal("a")]);
        assert_eq!(database("      <<: [*a, *b]\n"), [literal("a")]);
        assert_eq!(database("      <<: [*b, *a]\n"), [literal("b")]);
        assert!(refusal(&default_client("      <<: [1]\n")).contains("merge key"));
    }

    /// Each by the name it has in the file, and with no client left that would connect without it.
    #[test]
    fn a_setting_that_is_not_read_is_refused_by_name() {
        let client = |settings: &str| default_client(&format!("      uri: mongodb://db/app\n{settings}"));
        let hosts = |settings: &str| default_client(&format!("      hosts: [db]\n      database: app\n{settings}"));
        let section = |settings: &str| format!("{}{settings}", client(""));
        for (text, named) in [
            (client("      options:\n        ssl: \"true\"\n"), "`clients.default.options.ssl` is not true or false"),
            (client("      options:\n        ssl_verify: <%= ENV['V'] %>\n"), "`clients.default.options.ssl_verify` is not true or false"),
            (client("      options:\n        ssl_ca_cert: 1\n"), "`clients.default.options.ssl_ca_cert`"),
            (client("      options:\n        ssl_cert: client.pem\n"), "`clients.default.options.ssl_cert`"),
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
            (client("      database:\n"), "`uri` beside `database`"),
            (client("      hosts:\n"), "`uri` beside `database`"),
            (default_client("      uri:\n"), "`clients.default.uri` is empty"),
            (default_client("      uri: ''\n"), "`clients.default.uri` is empty"),
            (default_client("      hosts: [db]\n      database: ''\n"), "`clients.default.database` is empty"),
            (default_client("      hosts: [db]\n      database:\n"), "`clients.default.database` is empty"),
            (default_client("      hosts:\n      database: app\n"), "`clients.default.hosts` is empty"),
            (client("      s3cret: x\n"), "`clients.default` has a key that is none of Mongoid's settings"),
            (section("  s3cret:\n"), "it has a key that is none of Mongoid's settings"),
            (section("  options:\n    s3cret: 1\n"), "`options` has a key that is none of Mongoid's settings"),
            (section("    s3cret: x\n"), "`clients` has another client"),
            (default_client("      hosts: [db]\n"), "names no database"),
            (default_client("      database: app\n"), "names no hosts"),
            (default_client("      hosts: db:27017\n      database: app\n"), "`clients.default.hosts`"),
            (default_client("      hosts: [\"u:p@db\"]\n      database: app\n"), "`clients.default.hosts` has a host"),
            (default_client("      hosts: [\"db/x\"]\n      database: app\n"), "`clients.default.hosts` has a host"),
            (default_client("      hosts: [\"db?x\"]\n      database: app\n"), "`clients.default.hosts` has a host"),
            (default_client("      hosts: [\"db#x\"]\n      database: app\n"), "`clients.default.hosts` has a host"),
            (default_client("      hosts: [\"db,x\"]\n      database: app\n"), "`clients.default.hosts` has a host"),
            (default_client("      hosts: [\"db%31\"]\n      database: app\n"), "`clients.default.hosts` has a host"),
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
            "production:\n  clients:\n    default:\n      uri: mongodb://db/app\n      options:\n        ssl_key: x\n",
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
            default_client("      uri: mongodb://db/app\n      s3cret: x\n      \"mongodb://admin:s3cret@db\": 1\n"),
            default_client("      uri: mongodb://db/app\n      options:\n        s3cret: x\n"),
            default_client("      uri: mongodb://db/app\n    s3cret:\n  s3cret: x\n  options:\n    s3cret: 1\n  driver_options:\n    s3cret: 1\n"),
        ] {
            let said = refusal(&text);
            assert!(!said.contains("s3cret"), "{said}");
        }
    }

    /// What the Spinel tree's driver would skip, by name and with no value; what is left to a variable is left to the boot.
    #[test]
    fn the_spinel_target_refuses_what_its_driver_skips() {
        let gaps = |uri: &str| {
            let read = read(&default_client(&format!("      uri: \"{uri}\"\n")));
            assert_eq!(read.refusals, [], "{uri}");
            spinel_gaps(&read)
        };
        for (uri, named) in [
            ("mongodb+srv://u:s3cret@db.example.net/app?w=1", "`w`"),
            ("mongodb://db/app?tlsCAFile=s3cret", "`tlsCAFile` in `clients.default.uri` is for TLS"),
            ("mongodb://db/app?tls=true&tlsCertificateKeyFile=s3cret", "`tlsCertificateKeyFile`"),
            ("mongodb://db/app?srvMaxHosts=2", "`srvMaxHosts` in `clients.default.uri` is for a mongodb+srv:// URI"),
            ("mongodb://<%= ENV['H'] %>/app?w=<%= ENV['W'] %>", "`w`"),
            ("mongodb://db/app?w=1", "`w`"),
            ("mongodb://db/app?readPreference=secondary", "`readPreference`"),
            ("mongodb://db/app?readConcernLevel=majority", "`readConcernLevel`"),
            ("mongodb://db/app?journal=true", "`journal`"),
            ("mongodb://db/app?compressors=zlib", "`compressors`"),
            ("mongodb://db/app?retryWrites=true", "`retryWrites`"),
            ("mongodb://db/app?serverSelectionTimeoutMS=5", "`serverSelectionTimeoutMS`"),
            ("mongodb://db/app?authMechanism=PLAIN", "`authMechanism`"),
            ("mongodb://db/app?loadBalanced=true", "`loadBalanced`"),
            ("mongodb://db/app?s3cret=1", "an option that is none of the driver's"),
        ] {
            let found = gaps(uri);
            assert_eq!(found.len(), 1, "{uri}: {found:?}");
            let (span, warning, detail) = &found[0];
            assert!(!warning && detail.contains(named) && !detail.contains("s3cret"), "{uri}: {detail}");
            assert_eq!((span.file, span.start, span.end), (FileId(1), 0, 10), "{uri}");
        }
        for uri in [
            "mongodb://u:p@a,b:1/app?replicaSet=rs&authSource=admin&appName=x&connectTimeoutMS=1&socketTimeoutMS=1&directConnection=false",
            "mongodb://db/app?tls=false&ssl=FALSE&readPreference=primary&authMechanism=SCRAM-SHA-256&loadBalanced=false",
            "mongodb://db/app?tls=<%= ENV['TLS'] %>&<%= ENV['OPTION'] %>=1",
            "mongodb://db/app?TLS=true&tlsCAFile=ca.pem&tlsInsecure=false&tlsAllowInvalidCertificates=false&tlsAllowInvalidHostnames=false",
            "mongodb+srv://u:<%= ENV['P'] %>@db.example.net/app?srvMaxHosts=2&srvServiceName=mongo",
            "<%= ENV.fetch('MONGODB_URI', 'mongodb+srv://db/app?w=1') %>",
        ] {
            assert_eq!(gaps(uri), [], "{uri}");
        }
        let pool = gaps("mongodb://db/app?maxPoolSize=5");
        assert!(pool.len() == 1 && pool[0].1 && pool[0].2.contains("`maxPoolSize`"), "{pool:?}");
        let pool = spinel_gaps(&read(&default_client("      hosts: [db]\n      database: app\n      options:\n        max_pool_size: 5\n")));
        assert!(pool.len() == 1 && pool[0].1 && pool[0].2.contains("`clients.default.options.max_pool_size`"), "{pool:?}");
    }

    #[test]
    fn the_options_for_tls_are_kept() {
        let client = read(&default_client(concat!(
            "      uri: <%= ENV['U'] %>\n      options:\n        ssl_ca_cert: <%= ENV['CA'] %>/ca.pem\n",
            "        ssl: true\n        ssl_verify_hostname: false\n",
        )));
        assert_eq!(client.refusals, []);
        let flag = |name: &str, on: bool| (name.to_string(), MongoidTlsOption::Flag(on));
        let path = MongoidTlsOption::Path(vec![RedisSetting::Env("CA".to_string()), literal("/ca.pem")]);
        assert_eq!(client.clients[0].tls, [("ssl_ca_cert".to_string(), path), flag("ssl", true), flag("ssl_verify_hostname", false)]);
    }

    /// Only an app that asks for TLS is built with it.
    #[test]
    fn what_asks_for_tls() {
        let asks = |settings: &str| asks_for_tls(&read(&default_client(settings)));
        for uri in [
            "mongodb+srv://db.example.net/app",
            "mongodb+srv://<%= ENV['HOST'] %>/app",
            "mongodb://db/app?TLS=true",
            "mongodb://db/app?ssl=<%= ENV['SSL'] %>",
            "<%= ENV.fetch('U', 'mongodb+srv://db.example.net/app') %>",
        ] {
            assert!(asks(&format!("      uri: \"{uri}\"\n")), "{uri}");
        }
        assert!(asks("      uri: <%= ENV['U'] %>\n      options:\n        ssl: true\n"));
        assert!(asks("      hosts: [db]\n      database: app\n      options:\n        ssl: true\n"));
        for settings in [
            "      uri: <%= ENV['U'] %>\n",
            "      uri: mongodb://db/app?tls=false\n",
            "      uri: <%= ENV['U'] %>\n      options:\n        ssl: false\n        ssl_ca_cert: ca.pem\n",
        ] {
            assert!(!asks(settings), "{settings}");
        }
    }
}
