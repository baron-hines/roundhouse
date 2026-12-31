# frozen_string_literal: true
# What a document's field makes of a value given to it: Mongoid 9.1's casts,
# which are not ActiveModel's. Flatcar's test/mongoid_oracle/casts.expected
# records them, and tests/mongoid_cast_runtime.rs compares the two.
#
# A field holds what its document stores: an instant in UTC for a Time,
# DateTime or Date, a BSON::Decimal128 for a BigDecimal, and the value itself
# for the rest. The `*_value` methods give what its reader answers.
require "bigdecimal"
require "bigdecimal/util"
require "date"
require "set"
require "time"
require_relative "../mongo_driver"

module Mongoid
  module Errors
    class UnknownAttribute < StandardError
    end
  end
end

module ActiveSupport
  class HashWithIndifferentAccess
    # Spinel before d51d9c8 looks the second key up in Hash's own `dig`, where a Symbol finds nothing.
    def dig(key, *rest)
      found = self[key]
      rest.each do |name|
        return nil if found.nil?
        found = found.is_a?(Hash) || found.is_a?(Array) ? found[name] : found.dig(name)
      end
      found
    end
  end
end

module MongoidCast
  def self.string(value)
    return nil if value.nil?
    value.is_a?(BigDecimal) ? value.to_s("F") : value.to_s
  end

  # Text that is a number in full, or none: "12abc" is not 12.
  def self.numeric?(text)
    return true if text.match?(/\A(?:NaN|-?Infinity)\z/)
    begin
      Float(text)
      true
    rescue ArgumentError
      false
    end
  end

  def self.integer(value)
    case value
    when String then numeric?(value) ? value.to_i : nil
    when Integer then value
    when Float then value.to_i
    when BigDecimal then value.to_i
    when Rational then value.to_i
    when DateTime then value.to_time.to_i
    when Time then value.to_i
    else nil
    end
  end

  def self.float(value)
    case value
    when String then numeric?(value) ? value.to_f : nil
    when Integer then value.to_f
    when Float then value
    when BigDecimal then value.to_f
    when Rational then value.to_f
    when DateTime then value.to_time.to_f
    when Time then value.to_f
    else nil
    end
  end

  # The text as it was given: a Decimal128 keeps 1.0 apart from 1, and refuses
  # " 12 ", "0x1f" and "1_000", which Mongoid takes for numbers.
  def self.decimal(value)
    case value
    when BSON::Decimal128 then value
    when String then numeric?(value) ? BSON::Decimal128.new(value) : nil
    when Integer, Float then BSON::Decimal128.new(value.to_s)
    when BigDecimal then BSON::Decimal128.new(decimal_text(value))
    # Mongoid holds a BigDecimal of this one, which the gem writes as 100.0.
    when Rational then BSON::Decimal128.new(value.to_d(32).to_s("F"))
    else nil
    end
  end

  # "0.1e3", which a Decimal128 keeps as 1E+2. A zero has no exponent.
  def self.decimal_text(value)
    text = value.to_s("E")
    return text unless value.zero?
    text.start_with?("-") ? "-0" : "0"
  end

  def self.decimal_value(stored)
    stored.nil? ? nil : BigDecimal(stored.to_s)
  end

  # The dot of 1.0 and 0.0 is any character, as it is in Mongoid, so "010" is false.
  def self.boolean(value)
    return nil if value.nil?
    text = value.to_s
    return true if text.match?(/\A(true|t|yes|y|on|1|1.0)\z/i)
    return false if text.match?(/\A(false|f|no|n|off|0|0.0)\z/i)
    nil
  end

  def self.time(value)
    case value
    when Time then value.getutc
    when DateTime then value.to_time.getutc
    when Date then ActiveSupport.local_time(value.year, value.month, value.day, 0, 0, 0, 0).getutc
    when Integer, Float then Time.at(value).getutc
    when String
      parsed = zone_time(value)
      parsed.nil? ? nil : parsed.getutc
    when Array
      parsed = parts_time(value)
      parsed.nil? ? nil : parsed.getutc
    else nil
    end
  end

  def self.time_value(stored)
    stored.nil? ? nil : ActiveSupport.present(stored)
  end

  def self.datetime_value(stored)
    stored.nil? ? nil : ActiveSupport.present(stored).to_datetime
  end

  # The day a time has in its own zone, as midnight UTC.
  def self.date(value)
    day = case value
    when DateTime then ActiveSupport.present(value.to_time)
    when Date, Time then value
    when Integer, Float then ActiveSupport.present(Time.at(value))
    when String then host_time(value)
    when Array then parts_time(value)
    else nil
    end
    day.nil? ? nil : Time.utc(day.year, day.month, day.day)
  end

  def self.date_value(stored)
    stored.nil? ? nil : Date.new(stored.year, stored.month, stored.day)
  end

  # What `numericality:` checks: the value as it was given, or as the document holds it.
  def self.number(given)
    case given
    when BSON::Decimal128 then BigDecimal(given.to_s)
    when BigDecimal then given
    when DateTime then given.to_time.to_f
    when Time then given.to_f
    else ActiveSupport.numericality_number(nil, given)
    end
  end

  # What a view's JSON reads of a time, or of a day.
  def self.time_text(stored)
    ActiveSupport.format_db_time(stored)
  end

  def self.date_text(stored)
    stored.nil? ? nil : stored.strftime("%Y-%m-%d")
  end

  # What is no id stays as it is, inside a list too.
  def self.object_id_of(value)
    case value
    when String
      return nil if value.strip.empty?
      MongoDriver.id?(value) ? MongoDriver.id(value) : value
    when Array
      ids = []
      value.each do |given|
        id = object_id_of(given)
        ids.push(id) unless id.nil?
      end
      ids
    when Hash
      hex = value["$oid"]
      return MongoDriver.id(hex.to_s) unless hex.nil?
      ids = {}
      value.each { |key, given| ids[key] = object_id_of(given) }
      ids
    else value
    end
  end

  def self.list(value)
    value = value.to_a if value.is_a?(Set)
    return nil unless value.is_a?(Array)
    value.map { |given| element(given) }
  end

  # A Symbol reads it too, as it does Mongoid's BSON::Document.
  def self.document(value)
    return nil unless value.is_a?(Hash)
    stored = ActiveSupport::HashWithIndifferentAccess.new
    value.each { |key, given| stored[key.to_s] = element(given) }
    stored
  end

  # A value inside a list or a document, which has no type of its own to cast to.
  def self.element(value)
    case value
    when DateTime, Time then time(value)
    when Date then Time.utc(value.year, value.month, value.day)
    when BigDecimal then decimal(value)
    when Array, Set then list(value)
    when Hash then document(value)
    when Range
      ends = {}
      ends["min"] = value.begin unless value.begin.nil?
      ends["max"] = value.end unless value.end.nil?
      ends["exclude_end"] = true if value.exclude_end?
      document(ends)
    else value
    end
  end

  # For a document's `dup`: its own Arrays and Hashes, and the same Strings, as Mongoid's.
  def self.copy(value)
    case value
    when Array then value.map { |given| copy(given) }
    when Hash
      copied = ActiveSupport::HashWithIndifferentAccess.new
      value.each { |key, given| copied[key.to_s] = copy(given) }
      copied
    else value
    end
  end

  # `document["extra.list.0"]`
  def self.nested(attributes, path)
    found = attributes
    path.split(".").each do |key|
      found = case found
      when Hash then found[key]
      when Array then key.match?(/\A\d+\z/) ? found[key.to_i] : nil
      else nil
      end
    end
    found
  end

  # Time.parse, whose zone is the host's where the text has none.
  def self.host_time(text)
    Time.parse(text, ActiveSupport.now)
  rescue ArgumentError
    nil
  end

  # Time.zone.parse, for the text that Time.parse takes.
  def self.zone_time(text)
    return nil if host_time(text).nil?
    begin
      ActiveSupport.zone_parse(text)
    rescue ArgumentError => e
      e.message.start_with?("unsupported time format") ? unzoned_time(text) : nil
    end
  end

  ZONED = /:\d{2}(?::\d{2}(?:\.\d+)?)?\s*(?:[ap]m\s*)?(?:z|utc|gmt|[ecmp][sd]t|[-+]\d{2}:?\d{2})\s*\z/i
  WORDS = /\b(?:(?:jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec|sun|mon|tue|wed|thu|fri|sat)[a-z]*|[ap]m)\b|\d(?:st|nd|rd|th|t(?=\d)|[ap]m)/i

  # Spinel's zone_parse knows fewer forms than its Time.parse, which reads the rest here: the clock's fields, in UTC,
  # and then the zone they are meant in. It raises where the text may name a zone, or a day of the year, that this
  # would miss.
  def self.unzoned_time(text)
    return ActiveSupport.present(Time.parse(text, ActiveSupport.now)) if text.match?(ZONED)
    if text.gsub(WORDS, " ").match?(/[a-z]|:\d+[^\s]*\s*[-+]/i) || text.match?(/\A\s*(?:\d{4}-?)?\d{3}\s*\z|\A\s*\d{5}\s*\z/)
      raise ArgumentError, "unsupported time format: #{text.inspect}"
    end
    now = ActiveSupport.now
    at = Time.parse(text + " UTC", Time.utc(now.year, now.month, now.day, 12))
    ActiveSupport.local_time(at.year, at.month, at.day, at.hour, at.min, at.sec, at.nsec)
  end

  # Time.zone.local(*parts)
  def self.parts_time(parts)
    return nil if parts.empty? || parts.length == 9 || parts.length > 10
    raise ArgumentError, "unsupported time parts: #{parts.inspect}" if parts.length == 10
    raise TypeError, "no implicit conversion of nil into Integer" if parts[0].nil?
    given = [1, 1, 1, 0, 0, 0, 0]
    parts.first(7).each_with_index do |part, i|
      next if part.nil?
      number = part_number(part, i == 1)
      return nil if number.nil?
      given[i] = number
    end
    second = parts[5]
    nsec = second.is_a?(Float) && parts[6].nil? ? ((second - second.to_i) * 1_000_000_000).round : given[6] * 1000
    begin
      ActiveSupport.local_time(given[0], given[1], given[2], given[3], given[4], given[5], nsec)
    rescue ArgumentError
      nil
    end
  end

  # Text is a whole number, or a month's name, or no part of a time.
  def self.part_number(part, month)
    case part
    when Integer then part
    when Float, Rational, BigDecimal then part.to_i
    when String
      name = %w[jan feb mar apr may jun jul aug sep oct nov dec].index(part.downcase)
      return name + 1 if month && !name.nil?
      part.match?(/\A\s*[-+]?\d+\s*\z/) ? part.to_i : nil
    else raise TypeError, "no implicit conversion of #{part.class} into Integer"
    end
  end
end
