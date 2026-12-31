# frozen_string_literal: true
# What a MongoDB URI may ask for in the Spinel tree. spinel-mongo skips an
# option it does not act on without a word, and TLS and mongodb+srv:// are not
# built into this tree: config/mongoid.rb asks here first, so that such a URI
# is an error when the app boots and not a connection it did not ask for.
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

  TLS = %w[
    ssl tls tlsAllowInvalidCertificates tlsAllowInvalidHostnames tlsCAFile
    tlsCertificateKeyFile tlsCertificateKeyFilePassword
    tlsDisableOCSPEndpointCheck tlsInsecure
  ].freeze

  SKIPPED = %w[
    authMechanismProperties compressors connect enableOverloadRetargeting fsync
    heartbeatFrequencyMS journal localThresholdMS maxAdaptiveRetries
    maxConnecting maxIdleTimeMS maxPoolSize maxStalenessSeconds minPoolSize
    readConcernLevel readPreference readPreferenceTags retryReads retryWrites
    serverMonitoringMode serverSelectionTimeoutMS srvMaxHosts srvServiceName
    timeoutMS w wTimeoutMS waitQueueTimeoutMS zlibCompressionLevel
  ].freeze

  # Raises for the first option that would not be kept. No message has any of
  # the URI's text: a name is one of those above.
  def self.check(uri)
    raise "The MongoDB URI is mongodb+srv://, which is not supported on the spinel target yet" if uri.start_with?("mongodb+srv://")
    at = uri.index("?")
    return nil if at.nil?
    uri[at + 1, uri.length - at - 1].to_s.split("&").each do |option|
      eq = option.index("=")
      # The driver refuses one with no value.
      next if eq.nil?
      MongoidSpinelUri.check_option(option[0, eq].to_s.downcase, option[eq + 1, option.length - eq - 1].to_s.downcase)
    end
    nil
  end

  def self.check_option(name, value)
    if name == "maxpoolsize"
      warn "The MongoDB URI's `maxPoolSize` has no effect on the spinel target: each process has one connection"
      return nil
    end
    return nil if name == "readpreference" && value == "primary"
    return nil if (name == "tls" || name == "ssl") && value == "false"
    unless MongoidSpinelUri.known(TLS, name).empty?
      raise "The MongoDB URI's `" + MongoidSpinelUri.known(TLS, name) + "`: TLS is not supported on the spinel target yet"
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
