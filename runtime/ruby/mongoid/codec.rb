# frozen_string_literal: true
# What a document's field holds for a value read from MongoDB, for the
# decoders src/lower/mongoid_codec.rs generates. A value of the field's own
# type is held as it is. Another program may have stored one of another type;
# the field then holds what Mongoid 9.1's reader answers for it, which is not
# always the cast an assignment gets (a number is no Time here).
#
# The gem reads a Decimal128 as a BigDecimal and spinel-mongo as a
# BSON::Decimal128. Each method takes both.
require_relative "cast"

module MongoidCodec
  def self.string(value)
    value.is_a?(String) ? value : MongoidCast.string(plain(value))
  end

  def self.integer(value)
    value.is_a?(Integer) ? value : MongoidCast.integer(plain(value))
  end

  # What the field holds of it: nil for a number no Integer is, NaN or infinity, for which `integer` raises when it is read.
  def self.held_integer(value)
    integer(value)
  rescue RangeError
    nil
  end

  def self.float(value)
    value.is_a?(Float) ? value : MongoidCast.float(plain(value))
  end

  def self.decimal(value)
    case value
    when BSON::Decimal128 then value
    # Not to_s("F"): 1E+6000 has more digits than a Decimal128 takes.
    when BigDecimal then BSON::Decimal128.new(value.to_s("E"))
    when Integer, Float then BSON::Decimal128.new(value.to_s)
    when String then decimal_from_text(value)
    else nil
    end
  end

  # What the field holds of it: nil for text past a Decimal128's digits or exponent, which `decimal_read` reads.
  def self.held_decimal(value)
    decimal(value)
  rescue BSON::Error
    nil
  end

  # What the reader answers for a value the field holds none of.
  def self.decimal_read(value)
    value.is_a?(String) && MongoidCast.numeric?(value) ? BigDecimal(value.strip) : nil
  end

  # Mongoid reads "1_000" and " 12 " here, though it refuses to assign them, and hex as 0.
  def self.decimal_from_text(text)
    return nil unless MongoidCast.numeric?(text)
    digits = text.strip.delete("_")
    BSON::Decimal128.new(digits.match?(/\A[+-]?0x/i) ? "0" : digits)
  end

  def self.boolean(value)
    return value if value == true || value == false
    MongoidCast.boolean(string(value))
  end

  def self.time(value)
    case value
    when Time then value
    when String
      parsed = MongoidCast.zone_time(value)
      parsed.nil? ? nil : parsed.getutc
    when BSON::Timestamp then Time.at(value.seconds).utc
    else nil
    end
  end

  def self.date(value)
    case value
    when Time then value
    when String
      day = MongoidCast.zone_time(value)
      day.nil? ? nil : Time.utc(day.year, day.month, day.day)
    else nil
    end
  end

  # Mongoid's reader answers whatever is stored. This one's type is a list's, so anything else is refused.
  def self.list(value, field)
    return nil if value.nil?
    raise TypeError, "#{field} is stored as a #{value.class}, not an Array" unless value.is_a?(Array)
    value.map { |element| plain(element) }
  end

  def self.document(value, field)
    return nil if value.nil?
    raise TypeError, "#{field} is stored as a #{value.class}, not a Hash" unless value.is_a?(Hash)
    plain_document(value)
  end

  # A stored value as the gem reads it, and Mongoid with it. A document is readable by Symbol too, as one assigned is.
  def self.plain(value)
    case value
    when BSON::Decimal128 then value.to_big_decimal
    when Array then value.map { |element| plain(element) }
    when Hash then plain_document(value)
    else value
    end
  end

  # One the record holds as it came. A decimal's digits are kept, but inside a list or a document, where it is plain.
  def self.kept(value)
    value.is_a?(BSON::Decimal128) ? value : plain(value)
  end

  # A record's value as the document sent has it. The program may have put a Date in a list, which spinel-mongo refuses
  # and the gem writes so.
  def self.sent(value)
    case value
    when DateTime then value.to_time.getutc
    when Date then midnight(value)
    when Array then value.map { |element| sent(element) }
    when Hash
      document = ActiveSupport::HashWithIndifferentAccess.new
      value.each { |key, element| document[key.to_s] = sent(element) }
      document
    else value
    end
  end

  # Whether a field that held `before` holds the same now. By hand, as the driver's own values are compared by what they
  # are and not by which object, and 1 is 1.0 as in Ruby.
  def self.same?(before, now)
    case before
    when Array
      return false unless now.is_a?(Array) && now.length == before.length
      before.each_with_index { |element, i| return false unless same?(element, now[i]) }
      true
    when Hash
      return false unless now.is_a?(Hash) && now.length == before.length
      before.each { |key, element| return false unless now.key?(key) && same?(element, now[key]) }
      true
    when BSON::Decimal128 then now.is_a?(BSON::Decimal128) && now.to_s == before.to_s
    when BSON::ObjectId then now.is_a?(BSON::ObjectId) && now.to_s == before.to_s
    else before == now
    end
  end

  # What Mongoid asks of a value about to be assigned: there a decimal is its number, whatever its digits.
  def self.same_number?(held, given)
    same?(
      held.is_a?(BSON::Decimal128) ? BigDecimal(held.to_s) : held,
      given.is_a?(BSON::Decimal128) ? BigDecimal(given.to_s) : given
    )
  end

  # By the day's number, as the gem: before 1582-10-15 a Date is Julian and a Time is not.
  def self.midnight(day)
    Time.at((day.jd - 2_440_588) * 86_400).utc
  end

  def self.plain_document(value)
    copy = ActiveSupport::HashWithIndifferentAccess.new
    value.each { |key, element| copy[key] = plain(element) }
    copy
  end
end
