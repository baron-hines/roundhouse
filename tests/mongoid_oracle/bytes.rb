# The bytes Mongoid 9.1.1 stores for a field, and those it has for the
# document once loaded, for values whose text in casts.expected hides what
# differs: a decimal's trailing zeros, and what lists and documents hold.
# Needs the mongoid gem and no server:
#
#   ruby tests/mongoid_oracle/bytes.rb > tests/mongoid_oracle/bytes.expected
#
# Each input is Ruby that the test's program runs too. A line is
# `input -> stored | stored after a load | what the reader answers then`.
require "mongoid"

Time.zone = "UTC"

INPUTS = {
  BigDecimal => [
    'BigDecimal("100")', 'BigDecimal("1.0")', 'BigDecimal("1.50")', 'BigDecimal("0")', 'BigDecimal("0.00")',
    'BigDecimal("-0.0100")', 'BigDecimal("1E+3")', 'BigDecimal("12345678901234567890.12")', 'BigDecimal("0.000000001")',
    'Rational(1, 2)', 'Rational(1, 3)', 'Rational(-20000, 3)', 'Rational(100, 1)',
    '100', '-20', '1.0', '100.0', '1e-7', '"100"', '"1.50"', '"0.00"', '"1E+3"', 'BSON::Decimal128.new("1.50")', 'BSON::Decimal128.new("100")'
  ],
  Array => [
    '[Time.utc(2026, 12, 30, 1, 2, 3, 456789)]', '[Time.new(2026, 12, 30, 1, 2, 3, "+02:00")]', '[Time.utc(1969, 12, 31, 23, 59, 59, 999999)]',
    '[BigDecimal("100"), BigDecimal("1.50"), BigDecimal("0")]', '[BSON::Decimal128.new("1.50")]',
    '[[BigDecimal("2.0"), [Time.utc(2026, 1, 2)]], {"at" => Time.utc(2026, 1, 2, 3, 4, 5, 678901), "cost" => BigDecimal("10")}]',
    '[1, 2147483648, -2147483649, 1.0, nil, true, "", BSON::ObjectId.from_string("64b7f0c2a1d3e4f5a6b7c8d9")]', '[{}, [], [[]]]'
  ],
  Hash => [
    '{"at" => Time.utc(2026, 12, 30, 1, 2, 3, 456789)}', '{"cost" => BigDecimal("100")}', '{"cost" => BigDecimal("1.50"), "none" => nil}',
    '{"cost" => BSON::Decimal128.new("1.50")}', '{"a" => {"b" => {"c" => [1, {"d" => 2147483648}]}}}',
    '{"a" => {"at" => Time.new(2026, 12, 30, 1, 2, 3, "-05:00"), "cost" => BigDecimal("0.10")}, "list" => [{"cost" => BigDecimal("3.00")}]}',
    '{a: {b: 1}, "c" => {d: BigDecimal("5.0")}}', '{"z" => 1, "a" => 2, "m" => {"y" => 1, "b" => 2}}', '{"a.b" => 1, "$c" => 2, "" => 3}'
  ]
}.freeze

def shown(value)
  case value
  when Time then "Time #{value.utc.iso8601(6)}"
  when BigDecimal then "BigDecimal #{value.to_s('F')}"
  when BSON::ObjectId then "ObjectId #{value}"
  when Array then "[#{value.map { |v| shown(v) }.join(', ')}]"
  when Hash then "{#{value.map { |k, v| "#{k.inspect} => #{shown(v)}" }.join(', ')}}"
  else value.inspect
  end
end

def hex(record)
  record.as_document.to_bson.to_s.unpack1("H*")
end

puts "Recorded by bytes.rb. Don't edit."
INPUTS.each do |type, inputs|
  model = Class.new { include Mongoid::Document; field :v, type: type }
  puts "", "== #{type}"
  inputs.each do |input|
    record = model.new(v: eval(input))
    record.id = "64b7f0c2a1d3e4f5a6b7c8d9"
    stored = hex(record)
    loaded = model.instantiate(BSON::Document.from_bson(BSON::ByteBuffer.new([stored].pack("H*"))))
    read = shown(loaded.v)
    puts "#{input} -> #{stored} | #{hex(loaded)} | #{read}"
  end
end
