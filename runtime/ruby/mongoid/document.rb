# frozen_string_literal: true
# Saving and loading a document: what `ActiveRecord::Base` and its `Relation`
# answer in an app whose models are Mongoid's (src/project.rs::
# apply_mongoid_tree). Loaded after every other reopen of the two, so these
# are the ones that count.
#
# A new document is written and a stored one is read, by its id or all of
# them. A save has no transaction around it and nothing to roll back; its
# commit callbacks run after the write. Whatever would write a stored
# document again, or read some of them, says that it is not supported yet.
require_relative "store"
require_relative "cast"

module MongoidDocument
  def self.refuse(what)
    raise "Mongoid: " + what + " is not supported yet"
  end

  # Mongoid's three-part text.
  def self.message(problem, summary, resolution)
    "\nmessage:\n  " + problem + "\nsummary:\n  " + summary + "\nresolution:\n  " + resolution
  end
end

module Mongoid
  # Each is a class of ActiveRecord's here where that has one like it, so
  # that the server answers it with the same status: 404 and 422.
  module Errors
    class DocumentNotFound < ActiveRecord::RecordNotFound
      def initialize(name, text, attributes = "")
        super(
          attributes == "" ? MongoidDocument.message(
            "Document(s) not found for class " + name + " with id(s) " + text + ".",
            "When calling " + name + ".find with an id or array of ids, each parameter must match a document in the database or this error will be raised. The search was for the id(s): " + text + " ... (1 total) and the following ids were not found: " + text + ".",
            "Search for an id that is in the database or set the Mongoid.raise_not_found_error configuration option to false, which will cause nil to be returned instead of raising this error when searching for a single id, or only the matched documents when searching for multiples."
          ) : MongoidDocument.message(
            "Document not found for class " + name + " with attributes " + attributes + ".",
            "When calling " + name + ".find_by with a hash of attributes, all attributes provided must match a document in the database or this error will be raised.",
            "Search for attributes that are in the database or set the Mongoid.raise_not_found_error configuration option to false, which will cause nil to be returned instead of raising this error."
          ),
          name,
          "_id",
          text
        )
      end
    end

    class InvalidFind < StandardError
      def initialize
        super(
          MongoidDocument.message(
            "Calling Document.find with nil is invalid.",
            "Document.find expects the parameters to be 1 or more ids, and will return a single document if 1 id is provided, otherwise an array of documents if multiple ids are provided.",
            "Most likely this is caused by passing parameters directly through to the find, and the parameter either is not present or the key from which it is accessed is incorrect."
          )
        )
      end
    end

    class Validations < ActiveRecord::RecordInvalid
      def initialize(document)
        super(document)
        @document = document
        @text = MongoidDocument.message(
          "Validation of " + document.class.name.to_s + " failed.",
          "The following errors were found: " + document.errors.join(", "),
          "Try persisting the document with valid data or remove the validations."
        )
      end

      def message
        @text
      end

      def document
        @document
      end
    end

    class ReadonlyDocument < ActiveRecord::ReadOnlyRecord
      def initialize(name)
        super(
          MongoidDocument.message(
            "Attempted to persist a readonly document of class '" + name + "'.",
            "Documents that are marked readonly cannot be persisted.",
            "Don't attempt to persist documents that are flagged as readonly."
          )
        )
      end
    end

    class Callback < ActiveRecord::RecordNotSaved
      def initialize(document, method)
        super(
          MongoidDocument.message(
            "Calling " + method + " on " + document.class.name.to_s + " resulted in a false return from a callback.",
            "If a before callback returns false when using Document.create!, Document#save!, or Document#update_attributes! this error will get raised since the document did not actually get saved.",
            "Double check all before callbacks to make sure they are not unintentionally returning false."
          ),
          document
        )
      end
    end
  end
end

module ActiveRecord
  class Base
    # An id as its text or itself. Text that is no id is looked for as it is, and finds nothing.
    # Not a Hash, which a request can send for an id and the server would read as a condition.
    def self.find(id)
      raise Mongoid::Errors::InvalidFind.new if id.nil?
      MongoidDocument.refuse("find with several ids") if id.is_a?(Array)
      MongoidDocument.refuse("find with a Hash") if id.is_a?(Hash)
      MongoidDocument.refuse("find under a scope") if _read_through_relation?
      found = _adapter_find_by_id(MongoidCast.object_id_of(id))
      raise Mongoid::Errors::DocumentNotFound.new(name.to_s, id.to_s) if found.nil?
      found
    end

    def self.create!(attrs = {})
      document = new(attrs)
      document._raise_unsaved("create!") unless document.save
      document
    end

    def self.in_batches(of: 1000, order: nil)
      MongoidDocument.refuse("in_batches")
      all
    end

    def self.find_each(order: :asc)
      MongoidDocument.refuse("find_each")
      all
    end

    def self.find_in_batches(batch_size: 1000, order: :asc)
      MongoidDocument.refuse("find_in_batches")
      all
    end

    # A read-only document is refused before it is validated.
    def save(validate: true, context: nil)
      _raise_readonly_record_error if readonly?
      return save_after_validation unless validate
      return false unless context.nil? ? valid? : valid?(context)
      _perform_create_or_update
    end

    def save!(validate: true, context: nil)
      _raise_unsaved("save!") unless save(validate: validate, context: context)
      true
    end

    # What `save(validate: false)` is lowered to. The errors of an earlier validation go once it is written.
    def save_after_validation
      return false unless _perform_create_or_update
      @errors = []
      @error_details = []
      true
    end

    def save_after_validation!
      _raise_unsaved("save!") unless save_after_validation
      true
    end

    def _raise_readonly_record_error
      raise Mongoid::Errors::ReadonlyDocument.new(self.class.name.to_s)
    end

    def _raise_unsaved(method)
      raise Mongoid::Errors::Validations.new(self) unless errors.empty?
      raise Mongoid::Errors::Callback.new(self, method)
    end

    # The timestamps are set by a callback of Mongoid's, which its `include` puts ahead of the model's own.
    def _perform_create_or_update
      _raise_readonly_record_error if readonly?
      MongoidDocument.refuse("saving a document that is already stored (" + self.class.name.to_s + ")") unless new_record?
      return false if _halted_by_abort { before_save }
      fill_timestamps(true)
      return false if _halted_by_abort { before_create }
      # The gem would make one up that the document never hears of.
      raise "Mongoid: a document without an id is not saved (" + self.class.name.to_s + ")" if id.nil?
      Mongoid::Store.insert(self.class.table_name, __to_bson_document)
      @persisted = true
      __track_saved_changes(true)
      after_create
      after_save
      _run_commit_callbacks(0)
      true
    end

    # A model with `Mongoid::Timestamps` has its own (src/lower/document_accessors.rs).
    def fill_timestamps(creating)
      nil
    end

    # Each document has its own of these four (src/lower/mongoid_codec.rs).
    def __to_bson_document
      raise NotImplementedError, "__to_bson_document: subclasses must override"
    end

    def self._adapter_find_by_id(id)
      raise NotImplementedError, "_adapter_find_by_id: subclasses must override"
    end

    def self._adapter_all
      raise NotImplementedError, "_adapter_all: subclasses must override"
    end

    def self._adapter_count
      raise NotImplementedError, "_adapter_count: subclasses must override"
    end

    # Mongoid's is the one with the greatest id, and the last of `_adapter_all` need not be.
    def self._adapter_last
      MongoidDocument.refuse("last")
      nil
    end

    # These do nothing for a row's model to fill in, and a document has none yet: `delete` would say that it had deleted.
    def _adapter_update
      MongoidDocument.refuse("updating a document")
    end

    def _adapter_touch
      MongoidDocument.refuse("touching a document")
    end

    def _adapter_delete
      MongoidDocument.refuse("deleting a document")
    end

    def _adapter_reload
      MongoidDocument.refuse("reloading a document")
      nil
    end
  end

  class Relation
    # Whether nothing narrows it, orders it or changes what it answers.
    def _every_document?
      return false unless where_clauses.empty? && having_clauses.empty? && reference_names.empty?
      narrowed = 0
      structural_values.each { |part| narrowed += 1 unless part[1] == "" || (part[2] == "" && part[1] == "false") }
      narrowed == 0
    end

    def _refuse_a_query
      MongoidDocument.refuse("a query of " + key_model.name.to_s + " other than for all of its documents") unless _every_document?
      nil
    end

    def in_batches(of: 1000, order: :asc)
      MongoidDocument.refuse("in_batches")
      self
    end

    def find_each(order: :asc)
      MongoidDocument.refuse("find_each")
      self
    end

    def find_in_batches(batch_size: 1000, order: :asc)
      MongoidDocument.refuse("find_in_batches")
      self
    end

    def load_records
      return [] if null_relation?
      _refuse_a_query
      key_model._adapter_all
    end

    def count
      if block_given?
        n = 0
        loaded_records.each { |x| n += 1 if yield x }
        return n
      end
      return 0 if null_relation?
      _refuse_a_query
      key_model._adapter_count
    end

    def find_primary_key(id)
      _refuse_a_query
      key_model.find(id)
    end
  end
end
