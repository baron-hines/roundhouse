# What Mongoid 9.1.1 reads from a stored value that is not of its field's
# type, which casts.expected doesn't have: there each value was assigned
# first. Needs the mongoid gem and no server:
#
#   ruby tests/mongoid_oracle/loads.rb > tests/mongoid_oracle/loads.expected
#
# Each input is Ruby that the test's program runs too.
require "mongoid"

Time.zone = "UTC"

TYPES = {
  "String" => String, "Integer" => Integer, "Float" => Float, "BigDecimal" => BigDecimal,
  "Mongoid::Boolean" => Mongoid::Boolean, "Time" => Time, "DateTime" => DateTime, "Date" => Date,
  "BSON::ObjectId" => BSON::ObjectId, "Array" => Array, "Hash" => Hash
}.freeze

INPUTS = [
  'nil', '""', '"abc"', '"12"', '"12.5"', '" 12 "', '"1_000"', '"0x1f"', '"1e3"', '"true"', '"0"',
  '"2026-12-30"', '"2026-12-30T10:20:30.5+02:00"', '"30/12/2026"', '"12/30/2026"', '"64b7f0c2a1d3e4f5a6b7c8d9"',
  '0', '1', '12', '1099511627776', '12.7', '1.0', '1.0e+20', '0.0 / 0.0', 'true', 'false',
  'Time.utc(2026, 12, 30, 23, 20, 30, 500000)',
  'BSON::Decimal128.new("1")', 'BSON::Decimal128.new("1.00")', 'BSON::Decimal128.new("1.50")', 'BSON::Decimal128.new("1E+40")', 'BSON::Decimal128.new("NaN")',
  'BSON::ObjectId.from_string("64b7f0c2a1d3e4f5a6b7c8d9")',
  '[]', '[1, BSON::Decimal128.new("1.50"), [Time.utc(2026, 12, 30)]]',
  '{}', '{ "a" => 1, "b" => { "c" => BSON::Decimal128.new("1.50") } }',
  'BSON::Timestamp.new(5, 1)',
  '1.0 / 0.0', '"NaN"', '"Infinity"', '"1234567890123456789012345678901234567890.5"'
].freeze

def shown(value)
  case value
  when Time, ActiveSupport::TimeWithZone then "#{value.class} #{value.iso8601(6)}"
  when DateTime then "DateTime #{value.iso8601(6)}"
  when Date then "Date #{value.iso8601}"
  when BigDecimal then "BigDecimal #{value.to_s('F')}"
  when BSON::ObjectId then "ObjectId #{value}"
  when BSON::Timestamp then "Timestamp #{value.seconds}"
  when Array then "[#{value.map { |v| shown(v) }.join(', ')}]"
  when Hash then "{#{value.map { |k, v| "#{k.inspect} => #{shown(v)}" }.join(', ')}}"
  else value.inspect
  end
end

puts "Recorded by loads.rb. Don't edit."
TYPES.each do |name, type|
  model = Class.new { include Mongoid::Document; field :v, type: type }
  puts "", "== #{name}"
  INPUTS.each do |input|
    # Its text is an address.
    next if name == "String" && input.start_with?("BSON::Timestamp")
    # Read as a day of this month, or a second of this day.
    next if %w[Time DateTime Date].include?(name) && ['"12"', '" 12 "', '"12.5"'].include?(input)
    bytes = BSON::Document.new("_id" => BSON::ObjectId.new, "v" => eval(input)).to_bson
    read = begin
      shown(model.instantiate(BSON::Document.from_bson(bytes)).v)
    rescue StandardError => e
      "raises #{e.class}"
    end
    puts "#{input} -> #{read}"
  end
end
