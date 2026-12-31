# frozen_string_literal: true
# `ActiveRecord.adapter` for an app whose models are Mongoid's, in place of
# runtime/sqlite_adapter.rb (src/project.rs::apply_mongoid_tree). Every method
# of that contract takes a table or SQL, which a document has none of: what a
# document model asks for goes to Mongoid::Store (store.rb). A call that still
# comes here is one the app's models have no document form of, and says so.
module MongoAdapter
  # The value after each call is never reached: it gives the method the type
  # its callers are compiled for.
  def self.refuse(call)
    raise "MongoAdapter." + call + ": this app keeps its data in MongoDB, through Mongoid, and has no SQL database"
  end

  def self.each_row(sql)
    refuse("each_row")
    row = { "" => nil }
    yield row
    nil
  end

  def self.quote_column_name(name)
    refuse("quote_column_name")
    ""
  end

  def self.execute_ddl(sql)
    refuse("execute_ddl")
    nil
  end

  def self.changes
    refuse("changes")
    0
  end

  def self.all(table)
    refuse("all")
    []
  end

  def self.find(table, id)
    refuse("find")
    nil
  end

  def self.where(table, conditions)
    refuse("where")
    []
  end

  def self.count(table)
    refuse("count")
    0
  end

  def self.exists?(table, id)
    refuse("exists?")
    false
  end

  def self.insert(table, attrs)
    refuse("insert")
    0
  end

  def self.update(table, id, attrs)
    refuse("update")
    nil
  end

  def self.delete(table, id)
    refuse("delete")
    nil
  end

  def self.delete_all(table)
    refuse("delete_all")
    nil
  end

  def self.truncate(table)
    refuse("truncate")
    nil
  end

  def self.select_rows(sql)
    refuse("select_rows")
    []
  end

  def self.escape_value(value)
    refuse("escape_value")
    ""
  end
end
