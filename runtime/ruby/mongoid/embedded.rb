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
  end

  # A field's new value, or a whole document that an `embeds_one` was given.
  def set(path, value)
    return nil if path == "_id"
    under = MongoidUpdate.first_part(path)
    add(@pushed.key?(under) ? @later : @main, "$set", path, value)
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
    to = @set_under.key?(under) || pushed_under(under) > 1 ? @later : @main
    given = MongoidUpdate.changes(to, "$push")[path]
    if given.is_a?(Hash)
      given["$each"].push(document)
    else
      add(to, "$push", path, { "$each" => [document] })
    end
    nil
  end

  # Each update in the order it is sent, for the document `selector` finds.
  def each(selector)
    yield MongoidUpdate.placed(selector, @main) unless @main.empty?
    @later.each_key do |operator|
      left = MongoidUpdate.changes(@later, operator)
      until left.empty?
        batch = MongoidUpdate.batch(left)
        batch.each_key { |path| left.delete(path) }
        yield MongoidUpdate.placed(selector, { operator => batch })
      end
    end
    nil
  end

  # The last of those under each first part.
  def self.batch(left)
    last = {}
    left.each_key { |path| last[first_part(path)] = path }
    batch = {}
    last.each_value { |path| batch[path] = left[path] }
    batch
  end

  def self.first_part(path)
    dot = path.index(".")
    dot.nil? ? path : path[0, dot].to_s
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
    return path unless (1...(parts.length - 1)).count { |i| index?(parts[i].to_s) } == 1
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
    @pushed.values.count { |under| under == first }
  end
end
