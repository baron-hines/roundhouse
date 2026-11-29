# frozen_string_literal: true
# typed_store gem subset (spinel twin of the CRuby overlay's
# runtime/typed_store.rb), over Spinel's yaml package, whose dump and
# load answer what Psych's do: the column holds the gem's TypedHash as
# YAML, the declared defaults first (declaration order) and then any
# other stored key, written on every save (`settle`) and by each
# attribute writer (`write`).
#
# Not here: the overlay's `Accessor` (the store column read as a Hash).
require "yaml"

module TypedStore
  @cache_key = nil
  @cache_val = {}

  def self.parse(serialized)
    s = serialized.to_s
    return @cache_val if s == @cache_key
    h = s.empty? ? {} : YAML.safe_load(s)
    h = {} unless h.is_a?(Hash)
    @cache_key = s
    @cache_val = h
    h
  end

  # The stored value for `key`, or `default` when the hash carries no
  # entry (matching typed_store: an explicit stored nil stays nil).
  def self.read(serialized, key, default)
    h = parse(serialized)
    h.key?(key) ? h[key] : default
  end

  # ActiveModel's Integer cast, as an `s.integer` writer takes a value: blank is nil, true and false 1 and 0.
  def self.cast_integer(value)
    return nil if value.nil?
    return 1 if value == true
    return 0 if value == false
    return nil if value.is_a?(String) && value.strip.empty?
    value.to_i
  end

  # The gem's TypedHash over the stored text: the declared defaults in
  # declaration order, then what is stored (a stored key keeps a
  # default's place, another follows in stored order).
  def self.normalized(serialized, defaults)
    h = {}
    defaults.each { |k, v| h[k] = v }
    parse(serialized).each { |k, v| h[k] = v }
    h
  end

  # Returns the re-serialized store with `key` set — the caller
  # assigns it back to the column ivar.
  def self.write(serialized, key, value, defaults = {})
    h = normalized(serialized, defaults)
    h[key] = value
    @cache_key = nil
    YAML.dump(h)
  end

  # What the record saves: the TypedHash dumped, as the gem's attribute
  # type serializes it on every save (NULL stays NULL while it is empty).
  def self.settle(serialized, defaults)
    h = normalized(serialized, defaults)
    return serialized if h.empty?
    YAML.dump(h)
  end
end
