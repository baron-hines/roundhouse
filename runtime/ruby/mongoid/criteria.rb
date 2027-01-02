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
