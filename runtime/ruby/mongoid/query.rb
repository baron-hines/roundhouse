# frozen_string_literal: true
# What the queries of src/lower/arel/document_visitor.rs call: the casts a
# criteria gives its values, and the answers that are no documents.
#
# Mongoid casts a value it looks for (its `evolve`) otherwise than one it
# assigns: one that is not of the field's type is looked for as it is, and a
# list is looked for with each of its values cast. tests/mongoid_oracle/
# queries.expected records both.
#
# A Hash given at run time is a request's, as the compiler refuses any other.
# It is never read as operators: a String field looks for its text, as
# Mongoid does for ActionController::Parameters, and any other field refuses it.
require_relative "codec"
require_relative "store"

module MongoidQuery
  def self.string(value)
    case value
    when Array then value.map { |given| string(given) }
    when Range, Regexp then refused(value)
    else MongoidCast.string(value)
    end
  end

  # An Integer's and a Float's, which are one: 1.0 is looked for as 1.
  def self.number(value)
    case value
    when Array then value.map { |given| number(given) }
    when Integer then value
    when Float then whole(value)
    when BigDecimal then whole(value.to_f)
    when DateTime then whole(value.to_time.to_f)
    when Time then whole(value.to_f)
    when String then number_of_text(value, value)
    when BSON::ObjectId then number_of_text(value.to_s, value)
    else plain(value)
    end
  end

  def self.whole(number)
    number.finite? && number == number.floor ? number.to_i : number
  end

  # "010" is 8 and "0x1f" is 31, as in Ruby's own code. Text that is no number is looked for as it is.
  def self.number_of_text(text, given)
    return given if text.empty?
    digits = text.end_with?(".") ? text[0, text.length - 1].to_s : text
    return 0 if digits.empty?
    begin
      Integer(digits)
    rescue ArgumentError
      begin
        whole(Float(text))
      rescue ArgumentError
        given
      end
    end
  end

  def self.decimal(value)
    case value
    when Array then value.map { |given| decimal(given) }
    when String, Integer, Float, BigDecimal
      cast = MongoidCast.decimal(value)
      cast.nil? ? value : cast
    else plain(value)
    end
  end

  def self.boolean(value)
    return value.map { |given| boolean(given) } if value.is_a?(Array)
    cast = value.is_a?(Hash) ? nil : MongoidCast.boolean(value)
    cast.nil? ? plain(value) : cast
  end

  def self.time(value)
    case value
    when Array then value.map { |given| time(given) }
    when String, Integer, Float, Time, Date
      cast = MongoidCast.time(value)
      cast.nil? ? value : cast
    when BigDecimal then Time.at(value.to_r).getutc
    else plain(value)
    end
  end

  # A number's day is the one it is in UTC, where an assigned one's is the zone's.
  def self.date(value)
    case value
    when Array then value.map { |given| date(given) }
    when Integer, Float then day(Time.at(value).getutc)
    when BigDecimal then day(Time.at(value.to_r).getutc)
    when Date then Time.utc(value.year, value.month, value.day)
    when Time then day(value)
    when String
      cast = MongoidCast.date(value)
      cast.nil? ? value : cast
    else plain(value)
    end
  end

  def self.day(time)
    Time.utc(time.year, time.month, time.day)
  end

  # Text that is no id is looked for as it is, and finds nothing. A document is looked for by its own.
  def self.id(value)
    case value
    when Array then value.map { |given| id(given) }
    when String then MongoDriver.id?(value) ? MongoDriver.id(value) : value
    when ActiveRecord::Base then value.id
    else plain(value)
    end
  end

  # For a field with no type of its own to cast to: a list's or a Hash's.
  def self.plain(value)
    case value
    when Array then value.map { |given| plain(given) }
    when Hash then raise BSON::Error::UnserializableClass, "Value does not define its BSON serialized type: " + value.inspect
    when Range, Regexp, Symbol then refused(value)
    when BigDecimal then MongoidCast.decimal(value)
    when Date then MongoidCodec.sent(value)
    else value
    end
  end

  def self.refused(value)
    raise ArgumentError, "Mongoid: a query by a " + value.class.to_s + " is not supported yet"
  end

  # By the name the compiler gives the field's type.
  def self.cast(type, value)
    case type
    when "string" then string(value)
    when "number" then number(value)
    when "decimal" then decimal(value)
    when "boolean" then boolean(value)
    when "time" then time(value)
    when "date" then date(value)
    when "id" then id(value)
    else plain(value)
    end
  end

  # What `:field.in` and `:field.nin` are given. The server refuses anything but a list.
  def self.list(value)
    raise ArgumentError, "Mongoid: $in and $nin need an Array, not a " + value.class.to_s unless value.is_a?(Array)
    value
  end

  # What `in(field: value)` and `nin(field: value)` are given, which one value will do for.
  def self.listed(value)
    case value
    when Array then value
    when Range then value.to_a
    else [value]
    end
  end

  def self.count(name, filter)
    Mongoid::Store.count(name, filter)
  end

  def self.exists?(name, filter, sort, skip)
    Mongoid::Store.exists?(name, filter, sort, skip)
  end

  # What `uniqueness:` looks for of its own field, which Mongoid reads as the program does: a price of 1.50 is asked for as
  # 1.5. It asks for a scope's as they are stored.
  def self.held(stored)
    stored.is_a?(BSON::Decimal128) ? MongoidCast.decimal(MongoidCast.decimal_value(stored)) : stored
  end

  # Whether a document other than the one with `id` holds what `filter` says.
  def self.taken?(name, filter, new_record, id)
    asked = {}
    filter.each { |field, value| asked[field] = value }
    asked["_id"] = { "$ne" => id } unless new_record
    exists?(name, asked, {}, 0)
  end

  # Adds an equality to a filter. A second condition on one field does not replace the first.
  def self.narrow(filter, field, value)
    if filter.key?(field)
      more = filter["$and"]
      if more.is_a?(Array)
        more.push({ field => value })
      else
        filter["$and"] = [{ field => value }]
      end
    else
      filter[field] = value
    end
    filter
  end

  # `asked` has the conditions of a `find_by`, each as the field's name in the source, its stored name, its type and the value.
  def self.find_by(model, name, filter, sort, skip, limit, asked)
    asked.each { |condition| narrow(filter, condition[1].to_s, cast(condition[2].to_s, condition[3])) }
    found = Mongoid::Store.first(name, filter, sort, skip, limit)
    raise none_found(model, asked) if found.nil?
    found
  end

  def self.none_found(model, asked)
    attributes = asked.map { |condition| condition[0].to_s + condition[3].inspect }
    Mongoid::Errors::DocumentNotFound.new(model, "", "", "{" + attributes.join(", ") + "}")
  end

  def self.find(model, name, filter, sort, skip, limit, id)
    raise Mongoid::Errors::InvalidFind.new if id.nil?
    MongoidDocument.refuse("find with several ids") if id.is_a?(Array)
    MongoidDocument.refuse("find with a Hash") if id.is_a?(Hash)
    found = Mongoid::Store.first(name, narrow(filter, "_id", MongoidCast.object_id_of(id)), sort, skip, limit)
    raise Mongoid::Errors::DocumentNotFound.new(model, id.to_s) if found.nil?
    found
  end

  # `exists?(id)`, which asks the server nothing for nil and false.
  def self.id_exists?(name, filter, sort, skip, id)
    return false if id.nil? || id == false
    exists?(name, narrow(filter, "_id", id(id)), sort, skip)
  end

  # The stored values of some fields, a list of them for each document.
  def self.values(name, fields, filter, sort, skip, limit)
    found = []
    Mongoid::Store.read(name, filter, sort, skip, limit, fields) { |doc| found.push(MongoDriver.row(doc, fields)) }
    found
  end

  def self.pluck(name, field, type, filter, sort, skip, limit)
    values(name, [field], filter, sort, skip, limit).map { |row| read(type, row[0]) }
  end

  def self.pluck_rows(name, fields, types, filter, sort, skip, limit)
    values(name, fields, filter, sort, skip, limit).map do |row|
      answers = []
      row.each_with_index { |value, i| answers.push(read(types[i].to_s, value)) }
      answers
    end
  end

  def self.distinct(name, field, type, filter)
    Mongoid::Store.distinct(name, field, filter).map { |value| read(type, value) }
  end

  # A stored value as the field's reader answers it.
  def self.read(type, value)
    case type
    when "string" then MongoidCodec.string(value)
    when "integer" then MongoidCodec.integer(value)
    when "float" then MongoidCodec.float(value)
    when "decimal" then value.is_a?(String) ? MongoidCodec.decimal_read(value) : MongoidCast.decimal_value(MongoidCodec.decimal(value))
    when "boolean" then MongoidCodec.boolean(value)
    when "time" then MongoidCast.time_value(MongoidCodec.time(value))
    when "datetime" then MongoidCast.datetime_value(MongoidCodec.time(value))
    when "date" then MongoidCast.date_value(MongoidCodec.date(value))
    else MongoidCodec.plain(value)
    end
  end
end
