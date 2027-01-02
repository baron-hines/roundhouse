# frozen_string_literal: true
# Where a document model keeps its records: every command the generated code
# sends to MongoDB goes through here. Documents, filters and the values in
# them are the driver's own (BSON::Document, BSON::ObjectId, ...); only the
# codecs generated for a model read one.
require_relative "../mongo_driver"

module Mongoid
  # Drops every collection of the database, with its indexes: a test's own where it has one (`Store.isolate`).
  def self.purge!
    Store.purge
    true
  end

  # `purge!`, but for the collections themselves and their indexes.
  def self.truncate!
    Store.truncate
    true
  end

  module Store
    # Called again, it replaces the client it had. A URI the driver refuses
    # raises before that. `options` are the driver's own, which win over the
    # URI's.
    def self.configure(uri, options = {})
      opened = MongoDriver.open(uri, options)
      own = @own_name
      opened = MongoDriver.use(opened, own) unless own.nil?
      replaced = @client
      @client = opened
      MongoDriver.close(replaced) unless replaced.nil? || @closed
      @closed = false
      nil
    end

    # Gives a test file, `file`, a database to itself on the same server (test/test_helper.rb): named for the app's
    # and the file, with an id of its own, so that no other run has it, within MongoDB's 63 bytes. The server creates
    # it on the first write, and a later `configure` stays in it. Returns its name.
    def self.isolate(file)
      client = @client
      raise "Mongoid::Store: not configured (config/mongoid.yml has no client for this environment)" if client.nil? || @closed
      raise "Mongoid::Store: this process has a test database already" unless @own_name.nil?
      name = name_part(MongoDriver.database_name(client), 16) + "_" + name_part(file, 21) + "_" + MongoDriver.new_id
      @client = MongoDriver.use(client, name)
      @used = false
      @own_name = name
      @own_process = Process.pid
      name
    end

    def self.name_part(text, most)
      text.downcase.gsub(/[^a-z0-9_]/, "_")[0, most].to_s
    end

    # Empties the collections of the database `isolate` gave, between two tests. Never the app's.
    def self.clear
      client = @client
      raise "Mongoid::Store: only a test's own database is cleared" if client.nil? || @own_name.nil?
      MongoDriver.clear(client)
      nil
    end

    def self.purge
      MongoDriver.purge(opened)
      nil
    end

    def self.truncate
      MongoDriver.clear(opened)
      nil
    end

    # Drops the database `isolate` gave, and nothing where it gave none. Not from a process the test forked. A file that
    # asked for no document has none to drop, and may have no server.
    def self.drop_own
      client = @client
      return nil if client.nil? || @closed || !@used || @own_name.nil? || @own_process != Process.pid
      MongoDriver.drop(client)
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

    # The client, for what is about to be asked of the server.
    def self.opened
      client = @client
      raise "Mongoid::Store: not configured (config/mongoid.yml has no client for this environment, or Mongoid::Store.configure was not called)" if client.nil? || @closed
      @used = true
      client
    end

    def self.collection(name)
      MongoDriver.collection(opened, name)
    end

    # `doc` has its _id already.
    def self.insert(name, doc)
      MongoDriver.insert(collection(name), doc)
      nil
    end

    def self.find_one(name, filter)
      MongoDriver.first(collection(name), filter)
    end

    # The first one the server has. Sends no limit but the one it is given, and neither do Mongoid's find and find_by.
    def self.first(name, filter, sort, skip, limit)
      MongoDriver.first_of(collection(name), filter, sort, skip, limit)
    end

    # Yields the documents with their _id and `fields` only.
    def self.read(name, filter, sort, skip, limit, fields, &block)
      MongoDriver.read(collection(name), filter, sort, skip, limit, fields, &block)
      nil
    end

    def self.exists?(name, filter, sort, skip)
      found = false
      read(name, filter, sort, skip, 1, ["_id"]) { |_doc| found = true }
      found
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

    # An update as it is, of the document that `filter` finds.
    def self.change(name, filter, operations)
      MongoDriver.update(collection(name), filter, operations)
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

    # The same fields in every document `filter` matches. Runs no callback.
    def self.update_all(name, filter, set)
      MongoDriver.update_all(collection(name), filter, { "$set" => set })
      nil
    end

    # Answers how many there were.
    def self.delete_all(name, filter)
      MongoDriver.delete_all(collection(name), filter)
    end

    def self.count(name, filter)
      MongoDriver.count(collection(name), filter)
    end

    def self.distinct(name, field, filter)
      MongoDriver.distinct(collection(name), field, filter)
    end

    # Builds one index, with MongoDB's own error where what is stored is against it.
    def self.create_index(name, keys, options)
      MongoDriver.create_index(collection(name), keys, options)
      nil
    end

    # Drops every index of the collection but the one on _id, whether a model declares it or not.
    def self.remove_indexes(name)
      MongoDriver.remove_indexes(collection(name))
      nil
    end
  end
end
