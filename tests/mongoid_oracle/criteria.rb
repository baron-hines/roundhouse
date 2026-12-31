# What Mongoid 9.1.1 asks the server for, with the mongo gem 2.26.0, for each spelling of a query that
# Roundhouse reads (tests/mongoid_criteria_ingest.rs). Needs both gems and a
# server. It only reads, from a database that does not exist:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/criteria.rb > tests/mongoid_oracle/criteria.expected
#
# Each query is a line of Ruby, followed by the command it sent: its
# conditions in order, whichever way Mongoid joined them, then what it sorts
# by, skips, limits to and reads.
gem "mongo", "2.26.0"
require "mongoid"

Mongo::Logger.logger.level = Logger::FATAL
Mongoid.configure do |config|
  config.clients.default = { uri: "#{ENV.fetch('MONGODB_URI')}/rh_criteria_oracle" }
end

class Shipment
  include Mongoid::Document
  field :name, type: String
  field :cargo, type: String
  field :weight_tons, type: Integer
  field :hazardous, type: Mongoid::Boolean
  field :rate, type: Float
  field :tags, type: Array
  field :wb, as: :waybill, type: String
end

QUERIES = <<~'RUBY'.lines(chomp: true).reject(&:empty?)
  Shipment.all
  Shipment.find("64b7f0c2a1d3e4f5a6b7c8d9")
  Shipment.where(hazardous: true).find("64b7f0c2a1d3e4f5a6b7c8d9")
  Shipment.find_by(name: "Coal")
  Shipment.find_by(:weight_tons.gt => 5, name: "Coal")
  Shipment.find_by!(name: "Coal")
  Shipment.order_by(name: :desc).where(hazardous: true).find_by(name: "Coal")

  Shipment.where(name: "Coal")
  Shipment.where("name" => "Coal")
  Shipment.where({ name: "Coal" })
  Shipment.where(name: "Coal", hazardous: true)
  Shipment.where(name: "Coal").where(weight_tons: 130)
  Shipment.where(name: "Coal").where(name: "Steel")
  Shipment.where(rate: nil)
  Shipment.where(rate: 1.5)
  Shipment.where(tags: "bulk")
  Shipment.where(tags: ["bulk", "2"])
  Shipment.where(tags: [])
  Shipment.where(weight_tons: [10, 20])
  Shipment.where(id: ["64b7f0c2a1d3e4f5a6b7c8d9"])
  Shipment.where(waybill: "WB-1")
  Shipment.where(wb: "WB-1")
  Shipment.where(id: "64b7f0c2a1d3e4f5a6b7c8d9")
  Shipment.where(_id: "64b7f0c2a1d3e4f5a6b7c8d9")

  Shipment.where(:weight_tons.gt => 18)
  Shipment.where(:weight_tons.gte => 18)
  Shipment.where(:weight_tons.lt => 18)
  Shipment.where(:weight_tons.lte => 18)
  Shipment.where(:weight_tons.ne => 18)
  Shipment.where(:name.in => ["Coal", "Steel"])
  Shipment.where(:name.nin => ["Coal", "Steel"])
  Shipment.where(:weight_tons.gt => 4, :weight_tons.lte => 130, name: "Coal")

  Shipment.where(weight_tons: { "$gt" => 18 })
  Shipment.where(weight_tons: { "$gte" => 18 })
  Shipment.where(weight_tons: { "$lt" => 18 })
  Shipment.where(weight_tons: { "$lte" => 18 })
  Shipment.where(weight_tons: { "$ne" => 18 })
  Shipment.where(name: { "$in" => ["Coal", "Steel"] })
  Shipment.where(name: { "$nin" => ["Coal", "Steel"] })
  Shipment.where(weight_tons: { "$gt": 4, "$lte": 130 })

  Shipment.gt(weight_tons: 18)
  Shipment.gte(weight_tons: 18)
  Shipment.lt(weight_tons: 18)
  Shipment.lte(weight_tons: 18)
  Shipment.ne(weight_tons: 18)
  Shipment.in(name: ["Coal", "Steel"])
  Shipment.nin(name: ["Coal", "Steel"])
  Shipment.in(name: "Coal")
  Shipment.nin(name: nil)
  Shipment.any_in(name: ["Coal", "Steel"])
  Shipment.in(name: [])
  Shipment.nin(name: [])
  Shipment.where(:name.in => [])
  Shipment.where(name: { "$in" => [] })
  Shipment.gt(rate: nil)
  Shipment.gt(weight_tons: 4, rate: 1.5).lt(weight_tons: 130)
  Shipment.gt(weight_tons: 4).gt(weight_tons: 9)
  Shipment.in(name: ["Coal", "Steel"]).in(name: ["Steel"])
  Shipment.where(weight_tons: 5).ne(weight_tons: 7)

  Shipment.order(name: :asc)
  Shipment.order(name: :desc, weight_tons: :asc)
  Shipment.order_by(name: :desc)
  Shipment.order_by(name: 1, weight_tons: -1)
  Shipment.order_by("name" => "DESC")
  Shipment.order_by("name asc, weight_tons desc")
  Shipment.order_by([:name, :desc])
  Shipment.order_by([[:name, :desc], [:weight_tons, 1]])
  Shipment.order_by({ name: 1 }, { weight_tons: -1 })
  Shipment.order_by(waybill: 1, id: -1)
  Shipment.order_by(name: 1).order_by(weight_tons: -1)
  Shipment.order_by(name: 1, weight_tons: 1).order_by(name: -1)

  Shipment.limit(2)
  Shipment.limit(2).limit(3)
  Shipment.skip(2)
  Shipment.offset(2)
  Shipment.order(name: :asc).skip(1).limit(2)

  Shipment.first
  Shipment.where(hazardous: false).first
  Shipment.order_by(name: :desc).first
  Shipment.skip(1).limit(5).first
  Shipment.first(2)
  Shipment.last
  Shipment.where(hazardous: false).last
  Shipment.order_by(name: :desc, weight_tons: 1).last
  Shipment.limit(5).last

  Shipment.count
  Shipment.where(hazardous: true).count
  Shipment.order(name: :asc).skip(1).limit(2).count
  Shipment.exists?
  Shipment.where(name: "Coal").exists?
  Shipment.exists?(name: "Coal")
  Shipment.where(hazardous: true).exists?(:weight_tons.gt => 5)
  Shipment.exists?("64b7f0c2a1d3e4f5a6b7c8d9")
  Shipment.order(name: :asc).skip(1).limit(5).exists?

  Shipment.pluck(:name)
  Shipment.pluck("name")
  Shipment.pluck(:waybill)
  Shipment.where(hazardous: true).order(name: :asc).limit(3).pluck(:name)
  Shipment.pluck(:name, :weight_tons)
  Shipment.distinct(:name)
  Shipment.where(hazardous: false).distinct(:weight_tons)
  Shipment.order(name: :asc).skip(1).limit(2).distinct(:name)
RUBY

def shown(value)
  case value
  when BSON::ObjectId then value.to_s.inspect
  when Array then "[#{value.map { |v| shown(v) }.join(', ')}]"
  else value.inspect
  end
end

def conditions(filter)
  filter.flat_map do |field, value|
    next value.flat_map { |one| conditions(one) } if field == "$and"
    next ["#{field} = #{shown(value)}"] unless value.is_a?(Hash)

    value.map { |operator, operand| "#{field} #{operator} #{shown(operand)}" }
  end
end

def described(command)
  stages = Array(command["pipeline"]).reduce({}) { |all, stage| all.merge(stage) }
  name = command.key?("aggregate") ? "count" : command.keys.first
  filter = command["filter"] || command["query"] || stages["$match"] || {}
  parts = [name == "distinct" ? "distinct #{command['key']}" : name]
  parts << "where #{conditions(filter).join(' and ')}" unless filter.empty?
  parts << "sort #{command['sort'].map { |field, way| "#{field} #{way}" }.join(', ')}" if command["sort"]
  skip = command["skip"] || stages["$skip"]
  limit = command["limit"] || stages["$limit"]
  parts << "skip #{skip}" if skip
  parts << "limit #{limit}" if limit
  parts << "read #{command['projection'].keys.join(', ')}" if command["projection"]
  parts.join("; ")
end

class Sent
  attr_reader :commands

  def initialize = @commands = []

  def started(event)
    @commands << event.command if %w[find aggregate distinct].include?(event.command_name)
  end

  def succeeded(_event) = nil
  def failed(_event) = nil
end

sent = Sent.new
Mongoid.default_client.subscribe(Mongo::Monitoring::COMMAND, sent)
QUERIES.each do |query|
  sent.commands.clear
  begin
    result = eval(query)
    result.to_a if result.is_a?(Mongoid::Criteria)
    raised = ""
  rescue Mongoid::Errors::DocumentNotFound
    raised = "; or raises"
  end
  raise "#{query} sent #{sent.commands.size} commands" unless sent.commands.size == 1

  puts query, "  #{described(sent.commands.first)}#{raised}"
end
