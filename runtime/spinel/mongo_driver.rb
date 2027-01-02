# frozen_string_literal: true
# What Mongoid::Store (runtime/ruby/mongoid/store.rb) asks of the MongoDB
# driver: spinel-mongo (https://github.com/baron-hines/spinel-mongo) under
# Spinel, and the mongo gem it is a port of under CRuby. Both are
# `require "mongo"` and answer the same calls. The driver's own objects are
# called here only, so that the store's bodies are typed without its classes.
require "mongo"

module MongoDriver
  # Whether the text is an id's 24 hex digits.
  def self.id?(text)
    BSON::ObjectId.legal?(text)
  end

  def self.id(text)
    BSON::ObjectId.from_string(text)
  end

  # Connects on first use, so a server that is down shows there. The driver's
  # errors quote the URI or a part of it, and where a password isn't
  # percent-encoded any part may be a piece of it: only the error's class is
  # passed on.
  def self.open(uri, options)
    client = nil
    refusal = ""
    begin
      client = Mongo::Client.new(uri, options)
    rescue StandardError => e
      refusal = e.class.name.to_s
    end
    # Not in the rescue, where the driver's error would come along as the cause.
    raise "The MongoDB driver can't use the URI it was given (" + refusal + "). The URI is not shown, as it may hold a password: check its scheme (mongodb:// or mongodb+srv://), its hosts and options, and that the user, the password and the database are percent-encoded" if client.nil?
    client
  end

  def self.close(client)
    client.close
    nil
  end

  def self.new_id
    BSON::ObjectId.new.to_s
  end

  def self.database_name(client)
    client.database.name
  end

  # Another database of the same server, with the connection and the credentials the client has.
  def self.use(client, name)
    client.use(name)
  end

  # Empties each collection of the client's database, and keeps its indexes.
  def self.clear(client)
    client.database.collection_names.each { |name| client[name].delete_many({}) }
    nil
  end

  # Drops each collection of the client's database.
  def self.purge(client)
    client.database.collection_names.each { |name| client[name].drop }
    nil
  end

  # Drops the client's database.
  def self.drop(client)
    client.database.command({ "dropDatabase" => 1 })
    nil
  end

  def self.collection(client, name)
    client[name]
  end

  def self.insert(collection, doc)
    collection.insert_one(doc)
    nil
  end

  # Sends no limit, as Mongoid's find and find_by send none.
  def self.first(collection, filter)
    collection.find(filter).first
  end

  # Yields every document found, however many batches they come in. An empty
  # sort, a skip of 0 and a limit of 0 ask for nothing.
  def self.each(collection, filter, sort, skip, limit)
    page(collection.find(filter), sort, skip, limit).each { |doc| yield doc }
    nil
  end

  def self.first_of(collection, filter, sort, skip, limit)
    page(collection.find(filter), sort, skip, limit).first
  end

  # `each`, of documents with their _id and `fields` only.
  def self.read(collection, filter, sort, skip, limit, fields)
    read = {}
    fields.each { |field| read[field] = 1 }
    page(collection.find(filter, { projection: read }), sort, skip, limit).each { |doc| yield doc }
    nil
  end

  # What `doc` holds under each of `fields`.
  def self.row(doc, fields)
    fields.map { |field| doc[field] }
  end

  def self.page(view, sort, skip, limit)
    view = view.sort(sort) if sort.length > 0
    view = view.skip(skip) if skip > 0
    view = view.limit(limit) if limit > 0
    view
  end

  def self.update(collection, filter, change)
    collection.update_one(filter, change)
    nil
  end

  def self.delete(collection, filter)
    collection.delete_one(filter)
    nil
  end

  # Every document `filter` matches.
  def self.update_all(collection, filter, change)
    collection.update_many(filter, change)
    nil
  end

  # How many there were.
  def self.delete_all(collection, filter)
    collection.delete_many(filter).deleted_count.to_i
  end

  def self.count(collection, filter)
    collection.count_documents(filter)
  end

  def self.distinct(collection, field, filter)
    collection.distinct(field, filter)
  end

  # Does nothing where the collection has the index already.
  def self.create_index(collection, keys, options)
    collection.indexes.create_one(keys, options)
    nil
  end

  # Drops every index but the one on _id, each by its keys. A collection there is none of has none, and the first one
  # the server refuses to drop is the last.
  def self.remove_indexes(collection)
    begin
      collection.indexes.each do |index|
        drop_index(collection, index["key"]) unless index["name"] == "_id_"
      end
    rescue Mongo::Error::OperationFailure
      nil
    end
    nil
  end

  def self.drop_index(collection, keys)
    collection.indexes.drop_one(keys)
    nil
  end
end
