# frozen_string_literal: true
# Where a document model keeps its records: every command the generated code
# sends to MongoDB goes through here. Documents, filters and the values in
# them are the driver's own (BSON::Document, BSON::ObjectId, ...); only the
# codecs generated for a model read one.
require_relative "../mongo_driver"

module Mongoid
  module Store
    # Called again, it replaces the client it had. A URI the driver refuses
    # raises before that.
    def self.configure(uri)
      opened = MongoDriver.open(uri)
      replaced = @client
      @client = opened
      MongoDriver.close(replaced) unless replaced.nil? || @closed
      @closed = false
      nil
    end

    # Before a fork, as a connection is one process's. `configure` opens the
    # next one. The client stays, marked closed: Spinel f70fa4ba stops
    # compiling the blocks given to `each` when it is set to nil here.
    def self.close
      client = @client
      MongoDriver.close(client) unless client.nil? || @closed
      @closed = true
      nil
    end

    def self.collection(name)
      client = @client
      raise "Mongoid::Store: not configured (config/mongoid.yml has no client for this environment, or Mongoid::Store.configure was not called)" if client.nil? || @closed
      MongoDriver.collection(client, name)
    end

    # `doc` has its _id already.
    def self.insert(name, doc)
      MongoDriver.insert(collection(name), doc)
      nil
    end

    def self.find_one(name, filter)
      MongoDriver.first(collection(name), filter)
    end

    # An empty sort, a skip of 0 and a limit of 0 ask for nothing.
    def self.each(name, filter, sort, skip, limit, &block)
      MongoDriver.each(collection(name), filter, sort, skip, limit, &block)
      nil
    end

    # `set` and `unset` hold the changed fields only. A field blanked to nil
    # is in `set`; only one that was removed is in `unset`. Sends nothing when
    # both are empty.
    def self.update(name, id, set, unset)
      change = {}
      change["$unset"] = unset if unset.length > 0
      change["$set"] = set if set.length > 0
      MongoDriver.update(collection(name), { "_id" => id }, change) if change.length > 0
      nil
    end

    # `added` is one embedded document, or { "$each" => [...] } for several.
    # `set` holds the parent's fields that go in the same update.
    def self.push(name, id, field, added, set)
      change = { "$push" => { field => added } }
      change["$set"] = set if set.length > 0
      MongoDriver.update(collection(name), { "_id" => id }, change)
      nil
    end

    def self.delete(name, id)
      MongoDriver.delete(collection(name), { "_id" => id })
      nil
    end

    def self.count(name, filter)
      MongoDriver.count(collection(name), filter)
    end

    def self.distinct(name, field, filter)
      MongoDriver.distinct(collection(name), field, filter)
    end
  end
end
