# frozen_string_literal: true
# What a document's field makes of a value given to it: Mongoid 9.1's casts,
# which are not ActiveModel's. Flatcar's test/mongoid_oracle/casts.expected
# records them, and tests/mongoid_cast_runtime.rs compares the two.
#
# A field holds what its document stores: an instant in UTC for a Time,
# DateTime or Date, a BSON::Decimal128 for a BigDecimal, and the value itself
# for the rest. The `*_value` methods give what its reader answers.
require "bigdecimal"
require "date"
require "time"
require_relative "../mongo_driver"

module Mongoid
  module Errors
    class UnknownAttribute < StandardError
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
    when BigDecimal then BSON::Decimal128.new(value.to_s("F"))
    else nil
    end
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
    return nil unless value.is_a?(Array)
    value.map { |given| element(given) }
  end

  def self.document(value)
    return nil unless value.is_a?(Hash)
    stored = {}
    value.each { |key, given| stored[key.to_s] = element(given) }
    stored
  end

  # A value inside a list or a document, which has no type of its own to cast to.
  def self.element(value)
    case value
    when DateTime, Time then time(value)
    when Date then Time.utc(value.year, value.month, value.day)
    when BigDecimal then decimal(value)
    when Array then list(value)
    when Hash then document(value)
    else value
    end
  end

  # Time.zone.parse, which is nil for text without a date and for a date that is none.
  def self.zone_time(text)
    return nil if text.strip.empty?
    begin
      ActiveSupport.zone_parse(day_first(text))
    rescue ArgumentError => e
      # Not nil: text this runtime can't read may be a time to Mongoid.
      raise if e.message.start_with?("unsupported time format")
      nil
    end
  end

  # Time.parse, whose zone is the host's where the text has none.
  def self.host_time(text)
    return nil if text.strip.empty?
    begin
      ActiveSupport.parse_time(day_first(text))
    rescue ArgumentError => e
      raise if e.message.start_with?("unsupported time format")
      nil
    end
  end

  # 30/12/2026 is read day first by Ruby, and not at all by Spinel's runtime.
  def self.day_first(text)
    m = /\A\s*(\d{1,2})[\/.-](\d{1,2})[\/.-](\d{4})(?!\d)(.*)\z/m.match(text)
    m.nil? ? text : "#{m[3]}-#{m[2]}-#{m[1]}#{m[4]}"
  end

  # Time.zone.local(*parts)
  def self.parts_time(parts)
    return nil if parts.empty?
    given = parts.map { |part| part.to_i }
    while given.length < 6
      given.push(given.length < 3 ? 1 : 0)
    end
    second = parts[5]
    nsec = second.is_a?(Float) ? ((second - second.to_i) * 1_000_000_000).round : 0
    begin
      ActiveSupport.local_time(given[0], given[1], given[2], given[3], given[4], given[5], nsec)
    rescue ArgumentError
      nil
    end
  end
end
