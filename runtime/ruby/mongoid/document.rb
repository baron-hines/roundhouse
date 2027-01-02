# frozen_string_literal: true
# Saving and loading a document: what `ActiveRecord::Base` and its `Relation`
# answer in an app whose models are Mongoid's (src/project.rs::
# apply_mongoid_tree). Loaded after every other reopen of the two, so these
# are the ones that count.
#
# A new document is written whole, and of a stored one the fields that have
# changed. One is read by its id, or all of them. A save has no transaction
# around it and nothing to roll back; its commit callbacks run after the
# write. Whatever would read some of the documents, or change one in the
# database alone, says that it is not supported yet.
#
# Which fields have changed is Mongoid's own reckoning: each keeps what it
# held before its first change (src/lower/document_accessors.rs), and is sent
# where it holds something else when the document is saved.
require_relative "store"
require_relative "cast"
require_relative "embedded"

module MongoidDocument
  def self.refuse(what)
    raise "Mongoid: " + what + " is not supported yet"
  end

  # In the order of their names, as Mongoid's `serializable_hash` has them.
  def self.by_name(fields)
    sorted = {}
    fields.keys.sort.each { |name| sorted[name] = fields[name] }
    sorted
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
      # `search` is the text as the summary has it: `find` puts dots after it, and `reload` does not. `find_by` gives the
      # attributes it looked for.
      def initialize(name, text, search = text + " ...", attributes = "")
        super(
          attributes == "" ? MongoidDocument.message(
            "Document(s) not found for class " + name + " with id(s) " + text + ".",
            "When calling " + name + ".find with an id or array of ids, each parameter must match a document in the database or this error will be raised. The search was for the id(s): " + search + " (1 total) and the following ids were not found: " + text + ".",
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

    class DocumentNotDestroyed < ActiveRecord::RecordNotDestroyed
      def initialize(document)
        name = document.class.name.to_s
        super(
          MongoidDocument.message(
            name + " with id " + document.id.inspect + " was not destroyed.",
            "When calling " + name + "#destroy! and a callback halts the destroy callback chain by returning a false value, the deletion will not actually occur.",
            "Check the before/after destroy callbacks to ensure that the return values are truthy for the chain to continue."
          ),
          document
        )
      end
    end

    class DeleteRestriction < ActiveRecord::DeleteRestrictionError
      def initialize(name, relation)
        super(
          MongoidDocument.message(
            "Cannot destroy " + name + " because of dependent '" + relation + "'.",
            "When defining '" + relation + "' with a :dependent => :restrict_with_error, Mongoid will raise an error when attempting to destroy the " + name + " when the child '" + relation + "' still has documents in it.",
            "Don't attempt to delete the parent " + name + " when it has children, or change the dependent option on the association."
          )
        )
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

    class UnsavedDocument < StandardError
      def initialize(owner, name)
        super(
          MongoidDocument.message(
            "Attempted to save " + name + " before the parent " + owner + ".",
            "You cannot call create or create! through the association (" + name + ") whose parent (" + owner + ") is not already saved. This would cause the database to be out of sync since the child could potentially reference a nonexistent parent.",
            "Make sure to only use create or create! when the parent document " + owner + " is persisted."
          )
        )
      end
    end

    class NoParent < StandardError
      def initialize(name)
        super(
          MongoidDocument.message(
            "Cannot persist embedded document " + name + " without a parent document.",
            "If the document is embedded, in order to be persisted it must always have a reference to its parent document. This is most likely caused by either calling " + name + ".create or " + name + ".create! without setting the parent document as an attribute.",
            "Ensure that you've set the parent association if instantiating the embedded document directly, or always create new embedded documents via the parent association."
          )
        )
      end
    end

    class TooManyNestedAttributeRecords < StandardError
      # The gem's message has the documents where it means their name, and no number.
      def initialize(held)
        super(
          MongoidDocument.message(
            "Accepting nested attributes for " + held + " is limited to  documents.",
            "More documents were sent to be processed than the allowed limit.",
            "The limit is set as an option to the macro, for example: accepts_nested_attributes_for :" + held + ", limit: . Consider raising this limit or making sure no more are sent than the set value."
          )
        )
      end
    end

    class ImmutableAttribute < StandardError
      def initialize(name, text)
        super(
          MongoidDocument.message(
            "Attempted to change the immutable attribute '" + name + "' with the value: " + text + ".",
            "Immutable attributes can only have values set when the document is a new record.",
            "Do not attempt to update the value of '" + name + "' after the document is persisted."
          )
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

    def self.create(attrs = {})
      document = new(attrs)
      document.__save_given
      document.save
      document
    end

    def self.create!(attrs = {})
      document = new(attrs)
      document.__save_given
      document._raise_unsaved("create!") unless document.save
      document
    end

    # ---- Relations (src/lower/document_relations.rs writes each model's own) --------

    # Saves the documents `create` was given for a has_many, which Mongoid does ahead of their owner.
    def __save_given
      nil
    end

    # What `destroy` does to the documents that depend on this one, by each relation's `dependent:`. False when one of them
    # keeps it from going.
    def __release_dependents
      true
    end

    # It was deleted with others.
    def __note_gone
      @destroyed = true
      nil
    end

    # What was loaded of its relations is gone.
    def __forget_relations
      nil
    end

    # Its own fields, or a document inside it.
    def changed?
      !changes_to_save.empty? || __inside.any? { |document| document.__flagged? || document.changed? }
    end

    # Whether a document this one holds lets it be saved. A stored one that has not changed is not asked, nor one that is
    # asking this one.
    def __allows?(other)
      return true if other.__flagged? || other.destroyed? || (other.persisted? && !other.changed?)
      return true if other.__asking?
      before = @__asking
      @__asking = true
      begin
        other.valid?
      ensure
        @__asking = before
      end
    end

    def __asking?
      @__asking == true
    end

    # One that was never saved stays new once it is destroyed.
    def new_record?
      !@persisted
    end

    def persisted?
      @persisted && !@destroyed
    end

    # A destroyed document keeps its key, and has no `to_param` (src/lower/model_to_library/markers.rs).
    def to_key
      return nil unless @persisted || @destroyed
      [id.to_s]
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

    def save(validate: true, context: nil)
      return save_after_validation unless validate
      _refuse_unwritable
      return false unless context.nil? ? valid? : valid?(context)
      _perform_create_or_update
    end

    def save!(validate: true, context: nil)
      _raise_unsaved("save!") unless save(validate: validate, context: context)
      true
    end

    # What `save(validate: false)` is lowered to. The errors of an earlier validation go once it is written.
    def save_after_validation
      _refuse_unwritable
      return false unless _perform_create_or_update
      @errors = []
      @error_details = []
      true
    end

    def save_after_validation!
      _raise_unsaved("save!") unless save_after_validation
      true
    end

    # Before the validations, as in Mongoid.
    def _refuse_unwritable
      _raise_readonly_record_error if readonly?
      return nil if new_record?
      before = __changed
      return nil unless before.key?("_id")
      raise Mongoid::Errors::ImmutableAttribute.new("_id", id.to_s) unless MongoidCodec.same?(before["_id"], id)
      nil
    end

    def _raise_readonly_record_error
      raise Mongoid::Errors::ReadonlyDocument.new(self.class.name.to_s)
    end

    # `update!`, by the name Mongoid gives it in the error.
    def _save_updated!
      _raise_unsaved("update_attributes!") unless save
      true
    end

    def _raise_unsaved(method)
      raise Mongoid::Errors::Validations.new(self) unless errors.empty?
      raise Mongoid::Errors::Callback.new(self, method)
    end

    # The commit callbacks run whether a callback before them halted the write or not.
    def _perform_create_or_update
      __commit_inside
      saved = new_record? ? _create_document : _update_document
      _run_commit
      saved
    end

    # The timestamps are set by a callback of Mongoid's, which its `include` puts ahead of the model's own.
    def _create_document
      return false if _halted_by_abort { before_save }
      fill_timestamps(true)
      return false if _halted_by_abort { before_create }
      # The gem would make one up that the document never hears of.
      raise "Mongoid: a document without an id is not saved (" + self.class.name.to_s + ")" if id.nil?
      saving = __cascading("save")
      saving.each { |document| return false unless document.__before_save }
      creating = __cascading("create")
      creating.each { |document| return false unless document.__before_create }
      return false unless __insert
      __settle_saved
      creating.reverse.each { |document| document.after_create }
      saving.reverse.each { |document| document.__after_save }
      after_create
      __after_save
      true
    end

    def __settle_own
      fresh = new_record?
      @persisted = true
      __forget_whole
      __track_saved_changes(fresh)
      nil
    end

    def __mark_stored
      @persisted = true
      nil
    end

    # It is as one that was never saved.
    def __forget_stored
      @persisted = false
      nil
    end

    def _update_document
      updating = __cascading("update")
      kinds = updating.map { |document| document.__flagged? ? "destroy" : (document.new_record? ? "create" : "update") }
      return false if _halted_by_abort { before_save }
      fill_timestamps(false)
      return false if _halted_by_abort { before_update }
      saving = __cascading("save")
      saving.each { |document| return false unless document.__before_save }
      updating.each_with_index do |document, i|
        kind = kinds[i]
        return false unless kind == "destroy" ? document.__before_destroy : (kind == "create" ? document.__before_create : document.__before_update)
      end
      _adapter_update unless destroyed?
      __settle_saved
      (0...updating.length).to_a.reverse.each do |i|
        document = updating[i]
        case kinds[i]
        when "create" then document.after_create
        when "update" then document.after_update
        else
          document.__touch_owner
          document.after_destroy
        end
      end
      saving.reverse.each { |document| document.__after_save }
      after_update
      __after_save
      true
    end

    # Mongoid tells what was committed by what the document is: destroyed, just created, or neither, which a new one
    # whose save was halted is too.
    def _run_commit
      _run_commit_callbacks(destroyed? ? 2 : (previously_new_record? ? 0 : 1))
      nil
    end

    # The delete is sent for a new document too, and again for one that is gone.
    def destroy
      __destroy_as(true)
    end

    # `stored` is false for one that the next update writes another over.
    def __destroy_as(stored)
      _raise_readonly_record_error if readonly?
      __commit_inside
      done = false
      if __destroys_inside && __before_destroy && __release_dependents
        done = stored ? delete : __note_gone.nil?
        __touch_owner
        after_destroy
      end
      _run_commit
      done
    end

    def destroy!
      raise Mongoid::Errors::DocumentNotDestroyed.new(self) unless destroy
      true
    end

    def delete
      _raise_readonly_record_error if readonly?
      if __place.nil?
        raise Mongoid::Errors::NoParent.new(self.class.name.to_s) if __inside_only?
        _adapter_delete
      else
        __leave_owner
        __delete_within
      end
      @destroyed = true
      true
    end

    # What was assigned is gone, and the errors stay. A record that is marked read-only stays so.
    def reload(options = nil)
      _adapter_reload
      __forget_relations
      @saved_changes = nil
      @id_previously_changed = false
      @__before_last_save = nil
      self
    end

    # ---- What has changed ---------------------------------------------------

    # What the field `name` held before its first change is kept, a list or a Hash as a copy.
    def attribute_will_change!(name)
      key = __database_name(name)
      before = __changed
      before[key] = MongoidCast.copy(__held(key)) unless before.key?(key)
      nil
    end

    # Ahead of an assignment, whose value is `value` once cast.
    def _note_written(name, value)
      _refuse_destroyed
      attribute_will_change!(name) unless __changed.key?(name) || MongoidCodec.same_number?(__held(name), value)
      __removed.delete(name)
      nil
    end

    # Once a list or a Hash has been read, the program may change it in place.
    def _note_read(name, value)
      attribute_will_change!(name) if value.is_a?(Array) || value.is_a?(Hash)
      nil
    end

    def _note_removed(name)
      _refuse_destroyed
      attribute_will_change!(name)
      __removed.push(name) unless __removed.include?(name)
      nil
    end

    # Mongoid freezes the fields of one it has deleted.
    def _refuse_destroyed
      raise FrozenError, "can't modify a destroyed " + self.class.name.to_s if destroyed?
      nil
    end

    def clear_attribute_change(name)
      __changed.delete(__database_name(name))
      nil
    end

    # The changes have a field by its stored name, and these take either. A model with an `as:` field has its own.
    def __database_name(name)
      name.to_s
    end

    def attribute_changed?(name)
      changes_to_save.key?(__database_name(name))
    end

    def attribute_was(name)
      key = __database_name(name)
      pair = changes_to_save[key]
      pair.nil? ? __held(key) : pair[0]
    end

    def attribute_change(name)
      changes_to_save[__database_name(name)]
    end

    def saved_change_to_attribute?(name)
      saved_changes.key?(__database_name(name))
    end

    def saved_change_to_attribute(name)
      saved_changes[__database_name(name)]
    end

    # What it was before the last save, and what it is where that did not change it.
    def attribute_previously_was(name)
      key = __database_name(name)
      pair = saved_changes[key]
      return pair[0] unless pair.nil?
      before = _before_last_save
      before.nil? ? nil : before[key]
    end

    # Mongoid's is what the save before the last one left, which a change since then is not in.
    def attribute_before_last_save(name)
      before = _before_that
      before.nil? ? nil : before[__database_name(name)]
    end

    def _before_that
      @__before_that
    end

    # What the document holds now is what is stored: nothing is pending, and the last save's changes are what was.
    def __track_saved_changes(was_new)
      @saved_changes = changes_to_save
      @__before_that = @__before_last_save
      @__before_last_save = attributes
      __settle
      @id_previously_changed = was_new
      nil
    end

    def _note_hydrated
      __settle
      nil
    end

    # A model with `Mongoid::Timestamps` has its own (src/lower/document_accessors.rs).
    def fill_timestamps(creating)
      nil
    end

    # Each document has its own of these four (src/lower/mongoid_codec.rs).
    def __to_bson_document
      raise NotImplementedError, "__to_bson_document: subclasses must override"
    end

    def __reload_bson_document(doc)
      raise NotImplementedError, "__reload_bson_document: subclasses must override"
    end

    # Each has its own of these too (src/lower/document_accessors.rs).
    def __stored(name)
      nil
    end

    def __held(name)
      nil
    end

    def __changed
      {}
    end

    def __removed
      none = [""]
      none.clear
      none
    end

    def __settle
      nil
    end

    # The stored fields alone. Ruby's own would print a password's plain text.
    def inspect
      __inspected
    end

    def __inspected
      ""
    end

    # When it was last changed, in UTC and to the nanosecond.
    def cache_version
      changed = self[:updated_at]
      return nil unless changed.is_a?(Time)
      changed.getutc.strftime("%Y%m%d%H%M%S") + changed.nsec.to_s.rjust(9, "0")
    end

    # ---- JSON ---------------------------------------------------------------

    # Every field by its stored name, in the names' order (src/lower/document_accessors.rs), or those `only:` or
    # `except:` leaves, which are stored names too. What `methods:` names comes after them.
    def serializable_hash(options = nil)
      fields = _serializable_columns
      return fields if options.nil? || options.empty?
      MongoidDocument.refuse("include: in a document's JSON") if options.key?(:include)
      only = _json_option(options, :only)
      except = _json_option(options, :except)
      kept = {}
      fields.each do |name, value|
        kept[name] = value if only.empty? ? !except.include?(name) : only.include?(name)
      end
      _json_methods(options[:methods]).each { |name, value| kept[name] = value } if options.key?(:methods)
      kept
    end

    # Each model overrides it with its fields.
    def _serializable_columns
      {}
    end

    # A model with its own `serializable_hash` overrides it (src/ingest/own_serializable_hash.rs).
    def _own_serializable_json(_options)
      nil
    end

    def _json_of(hash)
      out = {}
      hash.each { |name, value| out[name] = value.respond_to?(:as_json) ? value.as_json : ActiveSupport::JSON.jsonable(value) }
      out
    end

    # Each names a method to call, which Spinel cannot do by a name it reads at run time. CRuby's own takes its place
    # (runtime/spinel/scaffold/ruby_overlay/runtime/active_record_serialization.rb).
    def _json_methods(_given)
      MongoidDocument.refuse("methods: in a document's JSON, on Spinel,")
      {}
    end

    def _json_option(options, key)
      given = options[key]
      return [] if given.nil?
      return given.map { |name| name.to_s } if given.is_a?(Array)
      [given.to_s]
    end

    def as_json(options = {})
      own = _own_serializable_json(options)
      return own unless own.nil?
      _json_of(serializable_hash(options))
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

    # Its own changes and those of the documents inside it (embedded.rb).
    def _adapter_update
      name = __collection_name
      selector = __selector
      holders = __all_inside
      __let_flagged_go
      holders.each { |document| document.__let_flagged_go }
      __updates.each(selector) { |operations| Mongoid::Store.change(name, selector, operations) }
      nil
    end

    def _adapter_delete
      Mongoid::Store.delete(self.class.table_name, id)
      nil
    end

    def _adapter_reload
      doc = Mongoid::Store.find_one(self.class.table_name, { "_id" => id })
      raise Mongoid::Errors::DocumentNotFound.new(self.class.name.to_s, id.to_s, id.to_s) if doc.nil?
      __reload_bson_document(doc)
      nil
    end

    def _adapter_touch
      MongoidDocument.refuse("touching a document")
    end

    # Mongoid's answers how many, not which.
    def self.destroy_all
      MongoidDocument.refuse("destroy_all")
      _adapter_all
    end

    # ActiveRecord's, of which Mongoid has none. Its `toggle` writes the database.
    def update_column(name, value)
      MongoidDocument.refuse("update_column")
      false
    end

    def update_columns(attributes)
      MongoidDocument.refuse("update_columns")
      false
    end

    def update_attribute!(name, value)
      MongoidDocument.refuse("update_attribute!")
      nil
    end

    def increment!(attribute, by = 1, touch: nil)
      MongoidDocument.refuse("increment!")
      self
    end

    def toggle(attribute)
      MongoidDocument.refuse("toggle")
      self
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

    def destroy_all
      MongoidDocument.refuse("destroy_all")
      load_records
    end

    def find_primary_key(id)
      _refuse_a_query
      key_model.find(id)
    end
  end
end
