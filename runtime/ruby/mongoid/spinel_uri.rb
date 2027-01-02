# frozen_string_literal: true
# What a MongoDB URI may ask for in the Spinel tree. spinel-mongo skips an
# option it does not act on without a word, and TLS is built only into the tree
# of an app whose config/mongoid.yml asks for it: config/mongoid.rb asks here
# first, so that such a URI is an error when the app boots and not a connection
# it did not ask for.
#
# The names are the mongo gem's own (Mongo::URI::OptionsMapper).
# src/ingest/mongoid_yml.rs reads the same lists for a URI that
# config/mongoid.yml writes out, and tests/mongoid_tree.rs compares ACTED_ON
# with the driver.
module MongoidSpinelUri
  ACTED_ON = %w[
    appName authMechanism authSource connectTimeoutMS directConnection
    loadBalanced replicaSet socketTimeoutMS
  ].freeze

  # Acted on where TLS is built in.
  TLS = %w[
    ssl tls tlsAllowInvalidCertificates tlsAllowInvalidHostnames tlsCAFile
    tlsInsecure
  ].freeze

  # Acted on in a mongodb+srv:// URI.
  SRV = %w[srvMaxHosts srvServiceName].freeze

  SKIPPED = %w[
    authMechanismProperties compressors connect enableOverloadRetargeting fsync
    heartbeatFrequencyMS journal localThresholdMS maxAdaptiveRetries
    maxConnecting maxIdleTimeMS maxPoolSize maxStalenessSeconds minPoolSize
    readConcernLevel readPreference readPreferenceTags retryReads retryWrites
    serverMonitoringMode serverSelectionTimeoutMS timeoutMS
    tlsCertificateKeyFile tlsCertificateKeyFilePassword
    tlsDisableOCSPEndpointCheck w wTimeoutMS waitQueueTimeoutMS
    zlibCompressionLevel
  ].freeze

  NO_TLS = "which needs TLS, and this app was built without it: put `ssl: true` in `clients.default.options` of config/mongoid.yml and build it again"

  # Raises for the first option that would not be kept. No message has any of
  # the URI's text: a name is one of those above.
  def self.check(uri, tls)
    srv = uri.start_with?("mongodb+srv://")
    raise "The MongoDB URI is mongodb+srv://, " + NO_TLS if srv && !tls
    at = uri.index("?")
    return nil if at.nil?
    uri[at + 1, uri.length - at - 1].to_s.split("&").each do |option|
      eq = option.index("=")
      # The driver refuses one with no value.
      next if eq.nil?
      MongoidSpinelUri.check_option(option[0, eq].to_s.downcase, option[eq + 1, option.length - eq - 1].to_s.downcase, tls, srv)
    end
    nil
  end

  def self.check_option(name, value, tls, srv)
    if name == "maxpoolsize"
      warn "The MongoDB URI's `maxPoolSize` has no effect on the spinel target: each process has one connection"
      return nil
    end
    return nil if name == "readpreference" && value == "primary"
    return nil if (name == "tls" || name == "ssl") && value == "false"
    unless MongoidSpinelUri.known(TLS, name).empty?
      return nil if tls
      raise "The MongoDB URI has `" + MongoidSpinelUri.known(TLS, name) + "`, " + NO_TLS
    end
    unless MongoidSpinelUri.known(SRV, name).empty?
      return nil if srv
      raise "The MongoDB URI's `" + MongoidSpinelUri.known(SRV, name) + "` is for a mongodb+srv:// one"
    end
    if name == "authmechanism" && value != "scram-sha-1" && value != "scram-sha-256"
      raise "The MongoDB URI's `authMechanism` is not supported on the spinel target, which has SCRAM-SHA-1 and SCRAM-SHA-256"
    end
    if name == "loadbalanced" && value != "false"
      raise "The MongoDB URI's `loadBalanced` is not supported on the spinel target"
    end
    return nil unless MongoidSpinelUri.known(ACTED_ON, name).empty?
    skipped = MongoidSpinelUri.known(SKIPPED, name)
    raise "The MongoDB URI has an option that is none of the driver's: check its name, and that the password is percent-encoded" if skipped.empty?
    raise "The MongoDB URI's `" + skipped + "` is not supported on the spinel target, whose driver would skip it"
  end

  # The option as it is written in the list, or "".
  def self.known(names, name)
    names.each { |known| return known if known.downcase == name }
    ""
  end
end
