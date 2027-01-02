# frozen_string_literal: true
# The updates one save of a document sends, its own changes and those of the
# documents inside it: Mongoid's `Atomic::Modifiers` and `Positional`.
#
# The server takes no update that changes a path twice, such as a field of
# `inspections.0` and a `$push` to `inspections`. What can't go with the rest
# is sent after it, in updates of its own. What is taken to conflict is what
# Mongoid takes to: a change under a list that was pushed to, and a push under
# a name that something was set in.
class MongoidUpdate
  def initialize
    @main = {}
    @later = {}
    @set_under = {}
    @pushed = {}
    @pulled = {}
  end

  # Documents taken out of a list, by their ids.
  def pull(path, ids)
    add(@main, "$pull", path, { "_id" => { "$in" => ids } })
    @pulled[MongoidUpdate.first_part(path)] = true
    nil
  end

  # A field's new value, or a whole document that an `embeds_one` was given.
  def set(path, value)
    return nil if path == "_id"
    under = MongoidUpdate.first_part(path)
    add(@pushed.key?(under) || @pulled.key?(under) ? @later : @main, "$set", path, value)
    @set_under[under] = true
    nil
  end

  # A field that was removed. One that is set in the same save is not.
  def unset(path)
    under = MongoidUpdate.first_part(path)
    if @set_under.key?(under)
      add(@later, "$unset", path, true) unless MongoidUpdate.changes(@main, "$set").key?(under)
    else
      add(@main, "$unset", path, true)
    end
    nil
  end

  # A new document at the end of a list.
  def push(path, document)
    under = MongoidUpdate.first_part(path)
    @pushed[path] = under
    to = @set_under.key?(under) || @pulled.key?(under) || pushed_under(under) > 1 ? @later : @main
    given = MongoidUpdate.changes(to, "$push")[path]
    if given.is_a?(Hash)
      given["$each"].push(document)
    else
      add(to, "$push", path, { "$each" => [document] })
    end
    nil
  end

  # What can be set in the first of them.
  def fields
    MongoidUpdate.changes(@main, "$set")
  end

  # Each update in the order it is sent, for the document `selector` finds.
  def each(selector)
    yield MongoidUpdate.placed(selector, @main) unless @main.empty?
    MongoidUpdate.operators(@later).each do |operator|
      left = MongoidUpdate.changes(@later, operator)
      until left.empty?
        batch = MongoidUpdate.batch(left)
        batch.keys.each { |path| left.delete(path) }
        yield MongoidUpdate.placed(selector, { operator => batch })
      end
    end
    nil
  end

  # The last of those under each first part.
  def self.batch(left)
    last = {}
    left.keys.each { |path| last[first_part(path)] = path }
    batch = {}
    last.values.each { |path| batch[path] = left[path] }
    batch
  end

  def self.first_part(path)
    dot = path.index(".")
    dot.nil? ? path : path[0, dot].to_s
  end

  def self.operators(operations)
    operations.keys
  end

  def self.changes(operations, operator)
    found = operations[operator]
    found.is_a?(Hash) ? found : {}
  end

  # With `$` for the index of a document that `selector` finds by its id. A path with two indexes keeps both.
  def self.placed(selector, operations)
    return operations if selector.length == 1 || selector.any? { |_name, value| value.nil? }
    lists = selector.keys.reject { |name| name == "_id" }.map { |name| name.sub("._id", "") }
    lists = lists.sort_by { |list| 0 - list.length }
    placed = {}
    operations.each do |operator, changes|
      moved = {}
      changes.each { |path, value| moved[place(lists, path)] = value } if changes.is_a?(Hash)
      placed[operator] = moved
    end
    placed
  end

  def self.place(lists, path)
    parts = path.split(".")
    # An index at the very end is in no path that a field or a list has.
    indexes = 0
    parts.each_with_index { |part, i| indexes += 1 if i > 0 && i < parts.length - 1 && index?(part) }
    return path unless indexes == 1
    lists.each do |list|
      next unless path.start_with?(list + ".")
      rest = path[(list.length + 1)..].to_s.split(".")
      return list + ".$." + rest[1..].to_a.join(".") if rest.length > 1 && index?(rest[0].to_s)
    end
    path
  end

  def self.index?(part)
    part != "" && part.delete("0-9") == ""
  end

  private

  def add(operations, operator, path, value)
    operations[operator] = {} unless operations.key?(operator)
    operations[operator][path] = value
    nil
  end

  def pushed_under(first)
    found = 0
    @pushed.values.each { |under| found += 1 if under == first }
    found
  end
end

# Where a document is kept: in which document, under what name, and how far
# down where that is a list. One that has none is the root.
class MongoidPlace
  def initialize(owner, name, many, cascades, touches)
    @owner = owner
    @name = name
    @many = many
    @cascades = cascades
    @touches = touches
    @index = 0
  end

  def owner
    @owner
  end

  def name
    @name
  end

  def many?
    @many
  end

  # Whether saving the owner runs the document's callbacks.
  def cascades?
    @cascades
  end

  # Whether saving the document moves the owner's `updated_at`.
  def touches?
    @touches
  end

  def index
    @index
  end

  def move_to(index)
    @index = index
    nil
  end

  # The list's or the document's own, without an index.
  def path
    above = @owner.__position
    above == "" ? @name : above + "." + @name
  end
end

# What a nested form sends for the documents inside another (src/ingest/nested_attributes.rs).
module MongoidNested
  # A list's, by the numbers a form gives them.
  def self.entries(given)
    found = []
    case given
    when Hash
      numbers = given.keys.map { |key| key.to_s.to_i }
      values = given.values
      places = (0...numbers.size).to_a.sort_by { |place| [numbers[place], place] }
      places.each { |place| found.push(entry(values[place])) }
    when Array then given.each { |one| found.push(entry(one)) }
    else raise ArgumentError, "Attributes for a nested association must be a Hash or an Array of them."
    end
    found
  end

  def self.entry(given)
    raise ArgumentError, "Attributes for a nested association must be a Hash." unless given.is_a?(Hash)
    found = ActiveSupport::HashWithIndifferentAccess.new
    given.each { |key, value| found[key.to_s] = value }
    found
  end

  def self.id_of(entry)
    entry["_id"].nil? ? entry["id"] : entry["_id"]
  end

  # Whether `name` is none of the document's own fields.
  def self.own?(name)
    name == "id" || name == "_id" || name == "_destroy"
  end

  def self.destroys?(entry)
    mark = entry["_destroy"]
    mark == true || mark == 1 || mark == "1" || mark == "true"
  end

  def self.blank?(entry)
    entry.all? { |key, value| key.to_s == "_destroy" || value.nil? || value == false || (value.respond_to?(:empty?) && value.empty?) || (value.is_a?(String) && value.strip == "") }
  end
end

module ActiveRecord
  class Base
    # ---- Each model's own (src/lower/document_embedded.rs) --------------------

    # The documents it has inside, in the order their relations are declared.
    def __inside
      __no_documents
    end

    # One of them is inside no more.
    def __let_go(name, document)
      nil
    end

    # It is in no document.
    def __unseat
      nil
    end

    # Whether its class is kept inside others only.
    def __inside_only?
      false
    end

    # Moves `updated_at`, where it has one.
    def __stamp(now)
      nil
    end

    # ---- Its place ------------------------------------------------------------

    def __place
      @__place
    end

    def __put(place)
      @__place = place
      nil
    end

    def __seat_in(owner, name, many, cascades, touches)
      place = @__place
      MongoidDocument.refuse("moving a stored document from one document into another") if persisted? && !place.nil? && !place.owner.equal?(owner)
      @__place = MongoidPlace.new(owner, name, many, cascades, touches)
      nil
    end

    def __move_to(index)
      place = @__place
      place.move_to(index) unless place.nil?
      nil
    end

    # Where its fields are in the root's document. A new one in a list has no index yet.
    def __position
      place = @__place
      return "" if place.nil?
      return place.path if !place.many? || new_record?
      place.path + "." + place.index.to_s
    end

    # What finds the root's document and, by their ids, those down to this one.
    def __selector
      place = @__place
      return { "_id" => id } if place.nil?
      found = place.owner.__selector
      found[place.path + "._id"] = id
      found
    end

    def __root
      place = @__place
      place.nil? ? self : place.owner.__root
    end

    def __collection_name
      place = @__place
      place.nil? ? self.class.table_name : place.owner.__collection_name
    end

    def __no_documents
      none = [self]
      none.clear
      none
    end

    # Those nearest the top first.
    def __all_inside
      found = __no_documents
      left = __inside
      until left.empty?
        further = __no_documents
        left.each do |document|
          found.push(document)
          document.__inside.each { |one| further.push(one) }
        end
        left = further
      end
      found
    end

    # Those whose callbacks run with its own. One that has not changed has none but for `create` and `destroy`.
    def __cascading(kind)
      found = __no_documents
      __gather_cascading(kind, found)
      found
    end

    def __gather_cascading(kind, found)
      always = kind == "create" || kind == "destroy"
      __inside.each do |document|
        place = document.__place
        next if place.nil? || !place.cascades?
        found.push(document) if always || document.new_record? || document.__flagged? || document.changed?
        document.__gather_cascading(kind, found)
      end
      nil
    end

    # ---- What has changed -----------------------------------------------------

    # The name of an `embeds_many` or `embeds_one` keeps its place among the fields while there is anything under it.
    def __note_within(name, any, before)
      if any
        __written.push(name) unless __written.include?(name)
      elsif before
        __written.delete(name)
      end
      nil
    end

    # Each model has its own (src/lower/document_accessors.rs).
    def __written
      none = [""]
      none.clear
      none
    end

    # Whether it is given several attributes at once. What is embedded is then sent with the rest when it is saved.
    def __assigning?
      __assigned_within > 0 && persisted?
    end

    def __assigning(given)
      @__assigning = __assigned_within + (given ? 1 : -1)
      nil
    end

    # How many of its writers of several are running: one may call another.
    def __assigned_within
      within = @__assigning
      within.nil? ? 0 : within
    end

    # It is taken out by its owner's next update.
    def __flag_out
      @__flagged = true
      nil
    end

    def __flagged?
      @__flagged == true
    end

    # What a form's `_destroy` box shows.
    def _destroy
      __flagged?
    end

    def flagged_for_destroy?
      __flagged?
    end

    def marked_for_destruction?
      __flagged?
    end

    def __pulled
      pulled = @__pulled
      return pulled unless pulled.nil?
      none = {}
      @__pulled = none
      none
    end

    def __let_flagged_go
      __inside.each do |document|
        place = document.__place
        next if place.nil? || !document.__flagged?
        __let_go(place.name, document)
        document.__note_gone
        ids = __pulled[place.name] || []
        ids.push(document.id)
        __pulled[place.name] = ids
      end
      nil
    end

    # The names of the lists that the next update has all of.
    def __whole
      whole = @__whole
      return whole unless whole.nil?
      none = [""]
      none.clear
      @__whole = none
      none
    end

    def __send_whole(name)
      __removed.delete(name)
      __whole.push(name) unless __whole.include?(name)
      nil
    end

    def __sends_whole?(name)
      __whole.include?(name)
    end

    def __forget_whole
      @__whole = nil
      @__pulled = nil
      nil
    end

    # Mongoid runs the callbacks of the ones it takes out when the next update is sent.
    def __refuse_cascading_out(name)
      MongoidDocument.refuse("taking documents out of `" + name + "`, which has `cascade_callbacks`, among other attributes")
      nil
    end

    # The next update removes `name`.
    def __send_none(name)
      __whole.delete(name)
      __removed.push(name) unless __removed.include?(name)
      nil
    end

    def __updates
      update = MongoidUpdate.new
      __add_changes(update)
      __all_inside.each { |document| document.__add_changes(update) }
      update
    end

    # In the order the fields changed. One removed is unset though it held nothing, and one assigned since is set alone.
    # What is inside a new document goes with that.
    def __add_changes(update)
      place = @__place
      return nil if !place.nil? && place.many? && place.owner.__sends_whole?(place.name)
      if new_record?
        return nil if place.nil? || !place.owner.persisted?
        if place.many?
          update.push(place.path, __to_bson_document)
        else
          update.set(place.path, __to_bson_document)
        end
        return nil
      end
      under = __position
      under = under + "." unless under == ""
      gone = __removed
      gone.each { |name| update.unset(under + name) }
      __pulled.each { |name, ids| update.pull(under + name, ids) }
      changed.each { |name| update.set(under + name, MongoidCodec.sent(__stored(name))) unless gone.include?(name) }
      __whole.each { |name| update.set(under + name, __stored(name)) }
      nil
    end

    # ---- Saving ---------------------------------------------------------------

    def __before_save
      !_halted_by_abort { before_save }
    end

    def __before_create
      fill_timestamps(true)
      !_halted_by_abort { before_create }
    end

    def __before_update
      fill_timestamps(false)
      !_halted_by_abort { before_update }
    end

    def __after_save
      __touch_owner
      after_save
      nil
    end

    # Those it has inside are saved with it, though none of them may have a callback.
    def __settle_saved
      inside = __all_inside
      inside.each { |document| document.__settle_own }
      __settle_own
      nil
    end

    # Mongoid runs these ahead of the save.
    def __commit_inside
      __cascading("commit").each do |document|
        document.__commit_inside
        document._run_commit
      end
      nil
    end

    # Whether it was written. One in a new document is written with that.
    def __insert
      place = @__place
      if place.nil?
        raise Mongoid::Errors::NoParent.new(self.class.name.to_s) if __inside_only?
        Mongoid::Store.insert(self.class.table_name, __to_bson_document)
        return true
      end
      owner = place.owner
      if owner.new_record?
        owner.save
        return owner.persisted?
      end
      touched = place.touches? ? owner.__touches(ActiveSupport.now) : {}
      @__touch_sent = !touched.empty?
      if place.many?
        operations = { "$push" => { place.path => __to_bson_document } }
        operations["$set"] = touched unless touched.empty?
      else
        set = { place.path => __to_bson_document }
        touched.each { |path, value| set[path] = value }
        operations = { "$set" => set }
      end
      owner.__send_within(operations)
      true
    end

    # An update of what is inside this one.
    def __send_within(operations)
      selector = __selector
      Mongoid::Store.change(__collection_name, selector, MongoidUpdate.placed(selector, operations))
      nil
    end

    def __change_within(operator, name, value)
      under = __position
      path = under == "" ? name : under + "." + name
      __send_within({ operator => { path => value } })
    end

    # Several that are added at once run these one by one, and are written though one of them halts.
    def __before_batch
      __before_save
      __before_create
      nil
    end

    def __after_batch
      __mark_stored
      after_create
      __after_save
      __settle_saved
      nil
    end

    # ---- Touching -------------------------------------------------------------

    # The `updated_at` of the document it is in, and of those that is in, move with what it saves or destroys.
    def __touch_owner
      place = @__place
      return nil if place.nil? || !place.touches?
      owner = place.owner
      if @__touch_sent == true
        @__touch_sent = false
      else
        root = owner.__root
        return nil if root.new_record?
        touched = owner.__touches(ActiveSupport.now)
        root.__send_within({ "$set" => touched }) unless touched.empty?
      end
      owner.__run_touched
      owner.__forget_touch
      nil
    end

    def __touches(now)
      __stamp(now)
      touched = {}
      __updates.fields.each { |path, value| touched[path] = value if path == "updated_at" || path.end_with?(".updated_at") }
      place = @__place
      place.owner.__touches(now).each { |path, value| touched[path] = value } unless place.nil? || !place.touches?
      touched
    end

    def __run_touched
      place = @__place
      place.owner.__run_touched unless place.nil? || !place.touches?
      after_touch
      nil
    end

    def __forget_touch
      __changed.delete("updated_at")
      place = @__place
      place.owner.__forget_touch unless place.nil? || !place.touches?
      nil
    end

    # ---- Removing -------------------------------------------------------------

    def __before_destroy
      !_halted_by_abort { before_destroy }
    end

    # The callbacks of those it has inside run ahead of its own. False when one of them halts.
    def __destroys_inside
      __cascading("destroy").each { |document| return false unless document.__destroyed_with_owner }
      true
    end

    def __destroyed_with_owner
      return false unless __destroys_inside && __before_destroy
      __touch_owner
      after_destroy
      true
    end

    def __leave_owner
      place = @__place
      place.owner.__let_go(place.name, self) unless place.nil?
      nil
    end

    # Takes those of its owner's that are stored as `documents` out, itself among them.
    def __pull_all(documents)
      place = @__place
      place.owner.__change_within("$pullAll", place.name, documents) unless place.nil? || !place.owner.persisted?
      nil
    end

    def __delete_within
      place = @__place
      return nil if place.nil? || !place.owner.persisted?
      if place.many?
        place.owner.__change_within("$pull", place.name, { "_id" => id })
      else
        place.owner.__change_within("$unset", place.name, true)
      end
      nil
    end
  end
end
