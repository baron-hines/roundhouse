//! An emitted Mongoid app that reaches its server over TLS, as config/mongoid.yml's `options` ask, and by a
//! `mongodb+srv://` URI.
//!
//!   ROUNDHOUSE_MONGO_TEST_URL=mongodb://127.0.0.1:27017 cargo test --test mongoid_tls_mongo_runtime
//!
//! The server there has no TLS, so `SERVER` stands before it: a Ruby process that takes TLS alone, with certificates it
//! makes, and passes what is in it on. It also answers the DNS questions that a `mongodb+srv://` URI asks. Without a
//! server, the `mongo` gem or `spin` a test says so and passes; with ROUNDHOUSE_MONGO_TEST_REQUIRED set it fails
//! (tests/support/mongo_probe.rs).

#[path = "support/emit_and_run.rs"]
mod emit_and_run;
#[path = "support/mongo_probe.rs"]
mod mongo_probe;
#[path = "support/mongoid_documents.rs"]
mod mongoid_documents;

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

use mongoid_documents::{on_cruby_in, on_spin, tiny_mongoid};
use roundhouse::project::BuildTarget;

/// Prints its ports for TLS and DNS and the files of two authorities, of which the first signed its certificate, for
/// the name localhost alone. It ends when its stdin does.
const SERVER: &str = r##"
require "openssl"
require "socket"
require "tmpdir"

def certificate(name, key, issuer, issuer_key, authority)
  cert = OpenSSL::X509::Certificate.new
  cert.version = 2
  cert.serial = rand(1..2**60)
  cert.subject = OpenSSL::X509::Name.parse("/CN=" + name)
  cert.issuer = issuer ? issuer.subject : cert.subject
  cert.public_key = key
  cert.not_before = Time.now - 3600
  cert.not_after = Time.now + 86_400
  extensions = OpenSSL::X509::ExtensionFactory.new(issuer || cert, cert)
  cert.add_extension(extensions.create_extension("basicConstraints", authority ? "CA:TRUE" : "CA:FALSE", true))
  cert.add_extension(extensions.create_extension("subjectAltName", "DNS:" + name)) unless authority
  cert.sign(issuer_key, "SHA256")
end

host, port = ARGV[0].delete_prefix("mongodb://").split("/").first.split(":")
dir = Dir.mktmpdir("roundhouse-tls")
at_exit { require "fileutils"; FileUtils.rm_rf(dir) }
authorities = ["ca", "other-ca"].map do |name|
  key = OpenSSL::PKey::RSA.new(2048)
  cert = certificate("roundhouse test " + name, key, nil, key, true)
  path = File.join(dir, name + ".pem")
  File.write(path, cert.to_pem)
  [path, cert, key]
end
key = OpenSSL::PKey::RSA.new(2048)
context = OpenSSL::SSL::SSLContext.new
context.add_certificate(certificate("localhost", key, authorities[0][1], authorities[0][2], false), key)
tcp = TCPServer.new("127.0.0.1", 0)
tls_port = tcp.addr[1]

Thread.new do
  loop do
    socket = tcp.accept
    Thread.new do
      inside = OpenSSL::SSL::SSLSocket.new(socket, context)
      inside.sync_close = true
      inside.accept
      server = TCPSocket.new(host, (port || 27017).to_i)
      [[inside, server], [server, inside]].map do |from, to|
        Thread.new do
          loop { to.write(from.readpartial(65_536)) }
        rescue StandardError
          [inside, server].each { |s| s.close rescue nil }
        end
      end.each(&:join)
    rescue StandardError
      socket.close rescue nil
    end
  end
end

# One SRV record for _mongodb._tcp.cluster0.example.net, and nothing for any other question.
dns = UDPSocket.new
dns.bind("127.0.0.1", 0)
Thread.new do
  loop do
    query, from = dns.recvfrom(512)
    finish = query.index("\0".b, 12) + 5
    asked = query.byteslice(12, finish - 12)
    target = ["shard-00", "example", "net"].map { |l| [l.length].pack("C") + l }.join + "\0"
    found = asked.start_with?("\x08_mongodb\x04_tcp\x08cluster0\x07example\x03net\0".b) && asked.getbyte(-3) == 33
    record = [0xc00c, 33, 1, 60, 6 + target.bytesize, 0, 0, tls_port].pack("nnnNnnnn") + target
    dns.send(query.byteslice(0, 2) + [0x8180, 1, found ? 1 : 0, 0, 0].pack("n5") + asked + (found ? record : ""), 0, from[3], from[1])
  end
end

puts [tls_port, dns.addr[1], authorities[0][0], authorities[1][0]].join("\t")
$stdout.flush
$stdin.read
"##;

struct Server {
    process: Child,
    tls_port: String,
    dns_port: String,
    ca: String,
    other_ca: String,
}

impl Server {
    fn before(url: &str) -> Server {
        let mut process = Command::new("ruby").args(["-e", SERVER, url]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("ruby");
        let mut line = String::new();
        BufReader::new(process.stdout.take().unwrap()).read_line(&mut line).expect("the TLS server's ports");
        let said: Vec<String> = line.trim_end().split('\t').map(str::to_string).collect();
        let [tls_port, dns_port, ca, other_ca] = said.try_into().unwrap_or_else(|said| panic!("the TLS server said {said:?}"));
        Server { process, tls_port, dns_port, ca, other_ca }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        drop(self.process.stdin.take());
        let _ = self.process.wait();
    }
}

/// The database a run wrote to, dropped whether it passed or not.
struct Database(String);

impl Drop for Database {
    fn drop(&mut self) {
        let script = "require 'mongo'; Mongo::Logger.logger.level = Logger::FATAL; Mongo::Client.new(ARGV[0]).database.drop";
        let _ = Command::new("ruby").args(["-e", script, &self.0]).output();
    }
}

/// The URI is all in a variable, so `ssl: true` is what the tree is built with TLS for.
fn app() -> emit_and_run::Overlay {
    tiny_mongoid().write(
        "config/mongoid.yml",
        concat!(
            "production:\n  clients:\n    default:\n      uri: <%= ENV[\"MONGODB_URI\"] %>\n",
            "      options:\n        ssl: true\n        ssl_ca_cert: <%= ENV[\"MONGODB_CA\"] %>\n",
        ),
    )
}

const PROGRAM: &str = r##"
def reached?
  Shipment.count
  "reached"
rescue StandardError
  "not reached"
end

Main.configure_default_adapter!
puts "over TLS: " + reached?
coal = Shipment.create!(name: "Coal", cargo: "bulk")
puts "found: " + Shipment.find(coal.id).name.to_s
Mongoid::Store.configure(ENV.fetch("MONGODB_URI"), { ssl: true, ssl_ca_cert: ENV.fetch("OTHER_CA") })
puts "signed by another authority: " + reached?
Mongoid::Store.configure(ENV.fetch("MONGODB_URI"))
puts "without TLS: " + reached?
MongoidConfig.configure("production")
puts "again: " + Shipment.count.to_s
"##;

const EXPECTED: &str = "over TLS: reached\nfound: Coal\nsigned by another authority: not reached\nwithout TLS: not reached\nagain: 1\n";

/// What DNS names is not this machine, so the connection to it is: only that, and where DNS is, are the test's own.
const SRV: &str = r##"
module Mongo
  class Client
    def default_resolver
      Mongo::Srv::Resolver.new(5.0, ["127.0.0.1"], ENV.fetch("DNS_PORT").to_i)
    end
  end

  class TLSConnector
    def open(host, port, connect_timeout, socket_timeout)
      puts "to " + host
      Mongo::TLSTransport.new("localhost", port, connect_timeout, socket_timeout, self)
    end
  end
end
ENV["MONGODB_URI"] = ENV.fetch("SRV_URI")
MongoidConfig.configure("production")
puts "by mongodb+srv: " + Shipment.count.to_s
"##;

fn run(test: &str, target: BuildTarget) {
    let Some(db) = mongo_probe::mongo_test_db(test) else { return };
    let server = Server::before(&db.url);
    let _dropped = Database(format!("{}/{}", db.url, db.database));
    // The gem looks for a server for 30 seconds unless told otherwise; spinel-mongo asks once.
    let wait = if target == BuildTarget::Ruby { "?serverSelectionTimeoutMS=2000" } else { "" };
    let uri = format!("mongodb://localhost:{}/{}{wait}", server.tls_port, db.database);
    let srv = format!("mongodb+srv://cluster0.example.net/{}", db.database);
    let env = [
        ("RAILS_ENV", "production"),
        ("SECRET_KEY_BASE", "tls"),
        ("MONGODB_URI", uri.as_str()),
        ("MONGODB_CA", server.ca.as_str()),
        ("OTHER_CA", server.other_ca.as_str()),
        ("SRV_URI", srv.as_str()),
        ("DNS_PORT", server.dns_port.as_str()),
    ];
    let (printed, expected) = match target {
        BuildTarget::Ruby => (on_cruby_in(test, app(), &format!("require_relative \"main\"\n{PROGRAM}"), &env), EXPECTED.to_string()),
        // The gem's own lookup is not ours to test.
        _ => (
            on_spin(test, app(), &format!("require_relative \"../main\"\n{PROGRAM}{SRV}"), &env),
            format!("{EXPECTED}to shard-00.example.net\nby mongodb+srv: 1\n"),
        ),
    };
    if let Some(printed) = printed {
        assert_eq!(printed, expected, "{test}");
    }
}

#[test]
fn over_tls_on_cruby() {
    run("over_tls_on_cruby", BuildTarget::Ruby);
}

#[test]
fn over_tls_and_by_srv_on_spinel() {
    run("over_tls_and_by_srv_on_spinel", BuildTarget::Spinel);
}
