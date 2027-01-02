# frozen_string_literal: true
# What the criteria classes of src/lower/document_criteria.rs call: how
# Mongoid puts conditions, sorts and pages together as the program runs.
# tests/mongoid_oracle/chains.expected records it.
#
# Nothing here changes what it is given: a criteria is never changed by
# what is made from it.
require_relative "query"

module Mongoid
  module Errors
    class CriteriaArgumentRequired < StandardError
      def initialize(method)
        super("Calling Criteria methods with nil arguments is not allowed: " + method)
      end
    end
  end
end

module MongoidCriteria
  def self.copied(filter)
    copy = {}
    filter.each { |field, value| copy[field] = value.is_a?(Array) ? value.dup : value }
    copy
  end

  # A default scope's condition gives way to the first one of the query's on that field. After it a second one on a field
  # goes in `$and`, unless both are operators and none is the other's.
  def self.narrowed(filter, conditions, defaults)
    found = copied(filter)
    given = []
    conditions.each do |field, value|
      if field == "$and"
        value.each { |more| more.each { |name, condition| add(found, name.to_s, condition) } }
      elsif defaults.include?(field) && !given.include?(field)
        found[field] = value
      else
        add(found, field, value)
      end
      given.push(field)
    end
    found
  end

  def self.add(found, field, value)
    had = found[field]
    if !found.key?(field)
      found[field] = value
    elsif apart?(had, value)
      both = {}
      had.keys.each { |operator| both[operator.to_s] = had[operator] }
      value.keys.each { |operator| both[operator.to_s] = value[operator] }
      found[field] = both
    elsif found.key?("$and")
      found["$and"].push({ field => value })
    else
      found["$and"] = [{ field => value }]
    end
    nil
  end

  # Whether both are operators, and none of one's is the other's.
  def self.apart?(had, value)
    return false unless operators?(had) && operators?(value)
    value.keys.none? { |operator| had.key?(operator) }
  end

  # The compiler writes every Hash there is in a filter: one that came in a request is never here.
  def self.operators?(value)
    return false unless value.is_a?(Hash)
    !value.empty? && value.keys.all? { |name| name.to_s.start_with?("$") }
  end

  # The fields with a default scope's condition still.
  def self.left(defaults, conditions)
    defaults.reject { |field| conditions.key?(field) }
  end

  # A filter for `find_by`, which adds its own conditions.
  def self.without(filter, defaults, asked)
    found = copied(filter)
    asked.each do |condition|
      field = condition[1].to_s
      found.delete(field) if defaults.include?(field)
    end
    found
  end

  # Conditions in a variable, by the fields' names in the source or the database. No value is read as operators, since a
  # request's Hash can't be told from another here.
  def self.conditions(given, fields)
    raise Mongoid::Errors::CriteriaArgumentRequired.new("where") if given.nil?
    raise ArgumentError, "Mongoid: where needs a Hash, not a " + given.class.to_s unless given.is_a?(Hash)
    found = {}
    given.each do |name, value|
      field = fields[name.to_s]
      raise ArgumentError, "Mongoid: no field is named " + name.to_s if field.nil?
      found[field[0].to_s] = MongoidQuery.cast(field[1].to_s, value)
    end
    found
  end

  # `filter` without the documents that have one of these ids.
  def self.except(filter, ids)
    found = copied(filter)
    others = { "$nor" => [{ "_id" => { "$in" => ids } }] }
    if found.key?("$and")
      found["$and"].push(others)
    else
      found["$and"] = [others]
    end
    found
  end

  # A field sorted by already keeps its place and takes the later direction.
  def self.sorted(order, more)
    found = {}
    order.each { |field, way| found[field] = way }
    more.each { |field, way| found[field] = way }
    found
  end

  # The relations to load with the documents, and those of their own: `trains` and `trains.cars`.
  def self.joined(paths, more)
    (paths + more).uniq
  end

  def self.heads(paths)
    paths.map { |path| path.split(".").first.to_s }.uniq
  end

  def self.under(paths, head)
    within = head + "."
    paths.select { |path| path.start_with?(within) }.map { |path| path.delete_prefix(within) }
  end

  # Each key once, in the order they were met.
  def self.keys(ids)
    met = {}
    ids.each { |id| met[id.to_s] = id unless id.nil? }
    met.values
  end

  def self.keyed(order)
    order.empty? ? { "_id" => 1 } : order
  end

  def self.backward(order)
    found = {}
    keyed(order).each { |field, way| found[field] = way == 1 ? -1 : 1 }
    found
  end

  # A limit or a skip, which can be a request's text. Given nil, Mongoid leaves what there was.
  def self.number(given, had)
    return had if given.nil?
    count = given.to_i
    raise ArgumentError, "Mongoid: a negative limit or skip is not supported yet" if count < 0
    count
  end
end

# How Mongoid searches the documents inside another, which it does in memory and by what they hold now.
# tests/mongoid_oracle/embedded_query.expected records it.
module MongoidSearch
  # `document` is as it is stored.
  def self.match?(document, filter)
    filter.each do |field, wanted|
      if field == "$and"
        return false unless wanted.all? { |more| match?(document, more) }
      else
        return false unless holds?(document[field], wanted)
      end
    end
    true
  end

  def self.holds?(value, wanted)
    return equal?(value, wanted) unless MongoidCriteria.operators?(wanted)
    wanted.each { |operator, given| return false unless fits?(operator.to_s, value, given) }
    true
  end

  def self.fits?(operator, value, given)
    case operator
    when "$ne" then !equal?(value, given)
    when "$in" then given.any? { |one| equal?(value, one) }
    when "$nin" then given.none? { |one| equal?(value, one) }
    else
      held = value.is_a?(Array) ? value : [value]
      held.any? { |one| beyond?(operator, one, given) }
    end
  end

  # A list is equal to one of its elements too.
  def self.equal?(value, wanted)
    return true if alike?(value, wanted)
    value.is_a?(Array) && value.any? { |one| alike?(one, wanted) }
  end

  def self.alike?(value, wanted)
    value.is_a?(BSON::Decimal128) || wanted.is_a?(BSON::Decimal128) ? rank(value) == rank(wanted) : MongoidCodec.same?(value, wanted)
  end

  # Values of two kinds are neither more nor less than each other.
  def self.beyond?(operator, value, given)
    return false unless kind(value) != "" && kind(value) == kind(given)
    order = compare(value, given)
    case operator
    when "$gt" then order > 0
    when "$gte" then order >= 0
    when "$lt" then order < 0
    when "$lte" then order <= 0
    else raise ArgumentError, "Mongoid: " + operator + " is not supported yet"
    end
  end

  def self.kind(value)
    case value
    when Integer, Float, BSON::Decimal128 then "number"
    when String then "string"
    when Time then "time"
    when BSON::ObjectId then "id"
    when true, false then "boolean"
    else ""
    end
  end

  # What a value is compared by.
  def self.rank(value)
    case value
    when BSON::Decimal128 then MongoidCast.decimal_value(value)
    when BSON::ObjectId then value.to_s
    when true then 1
    when false then 0
    else value
    end
  end

  # Below, at or above 0. nil comes after everything, where the server has it first.
  def self.compare(a, b)
    return 0 if a.nil? && b.nil?
    return 1 if a.nil?
    return -1 if b.nil?
    raise ArgumentError, "Mongoid: a " + a.class.to_s + " and a " + b.class.to_s + " can't be sorted" if kind(a) == "" || kind(a) != kind(b)
    above = rank(a)
    below = rank(b)
    return 0 if above == below
    above > below ? 1 : -1
  end

  # The places of `documents` in the order asked for. Those that are the same in it stay as they were.
  def self.places(documents, order)
    (0...documents.length).to_a.sort do |i, j|
      found = 0
      order.each do |field, way|
        found = compare(documents[i][field], documents[j][field]) * way if found == 0
      end
      found == 0 ? i - j : found
    end
  end

  # A filter with the conditions of a `find_by`.
  def self.asked(filter, asked)
    asked.each { |condition| MongoidQuery.narrow(filter, condition[1].to_s, MongoidQuery.cast(condition[2].to_s, condition[3])) }
    filter
  end
end
