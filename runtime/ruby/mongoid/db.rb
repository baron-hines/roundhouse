# frozen_string_literal: true
# The `Db` of an app whose models are Mongoid's, shipped as runtime/db.rb in
# place of the SQL one (src/project.rs::apply_mongoid_tree). Its documents are
# in MongoDB, behind Mongoid::Store (store.rb). The server, the executor, jobs
# and cable ask `Db` for a connection, a cache and a snapshot around their
# work, whatever the app keeps its data in: here those hooks do nothing.
# Whatever would run SQL, or read or write a piece of it, says that there is
# no SQL database.
#
# The contract is runtime/ruby/db.rbs, as for every other Db.
module Db
  def self.adapter_name
    "mongodb"
  end

  # The file of a SQL database. There is none: the URI is the store's, and may
  # hold a password.
  def self.database_path
    ""
  end

  # ── Connections, the query cache, snapshots, checkpoints ─────────

  def self.with_connection(timeout = 0.0)
    result = yield
    result
  end

  def self.without_foreign_keys
    result = yield
    result
  end

  # No SQL runs, so none is captured.
  def self.capture_sql
    log = [""]
    log.clear
    yield
    log
  end

  def self.configure(path, pool_size: 8, schema_search_path: "")
    nil
  end

  def self.close
    nil
  end

  def self.connection_slot(base)
    0
  end

  def self.enter_slot(index, base)
    nil
  end

  def self.hold_slot(index, base)
    nil
  end

  def self.leave_slot
    nil
  end

  def self.in_lease?
    false
  end

  def self.close_before_fork
    nil
  end

  def self.reopen_after_fork
    nil
  end

  def self.checkpoint_in_background!
    nil
  end

  def self.checkpoint_in_own_process!
    nil
  end

  def self.run_checkpointer
    nil
  end

  def self.query_cache_begin
    nil
  end

  def self.query_cache_end
    nil
  end

  def self.query_cache_enabled?
    false
  end

  def self.empty_query_cache
    nil
  end

  def self.qc_cursor_count
    0
  end

  def self.write_generation
    0
  end

  def self.read_snapshot_begin
    false
  end

  def self.read_snapshot_end
    false
  end

  def self.check_foreign_keys!
    nil
  end

  def self.record_query(sql)
    nil
  end

  def self.sql_trace?
    false
  end

  def self.sql_instrumenting?
    false
  end

  # ── What a thread has open (active_record/connection.rb) ─────────

  # Asked for a transaction to roll back when its thread is killed. None is
  # open here.
  def self.thread_aborting?
    false
  end

  def self.transaction_open?
    _txn_depth > 0
  end

  def self._txn_depth
    depth = Thread.current[:ar_txn_depth]
    depth.nil? ? 0 : depth
  end

  def self._txn_depth=(value)
    Thread.current[:ar_txn_depth] = value
  end

  def self._txn_joinable_bits
    bits = Thread.current[:ar_txn_joinable_bits]
    bits.nil? ? 0 : bits
  end

  def self._txn_joinable_bits=(value)
    Thread.current[:ar_txn_joinable_bits] = value
  end

  # Each list is seeded and cleared, so that its element type is known.
  def self._txn_records
    records = Thread.current[:ar_txn_records]
    if records.nil?
      records = [ActiveRecord::EnlistedRecord.new(ActiveRecord::Base.new, 0)]
      records.clear
      Thread.current[:ar_txn_records] = records
    end
    records
  end

  def self._txn_callbacks
    work = Thread.current[:ar_txn_callbacks]
    if work.nil?
      work = [-> { nil }]
      work.clear
      Thread.current[:ar_txn_callbacks] = work
    end
    work
  end

  def self._unscoped_tables
    tables = Thread.current[:ar_unscoped_tables]
    if tables.nil?
      tables = [""]
      tables.clear
      Thread.current[:ar_unscoped_tables] = tables
    end
    tables
  end

  def self._current_scopes
    Thread.current[:ar_current_scopes]
  end

  def self._push_current_scope(scope)
    scopes = Thread.current[:ar_current_scopes]
    if scopes.nil?
      scopes = [scope]
      Thread.current[:ar_current_scopes] = scopes
    else
      scopes << scope
    end
    scopes
  end

  # ── SQL ──────────────────────────────────────────────────────────

  # The value after each call is never reached: it gives the method the type
  # its callers are compiled for.
  def self.refuse(call)
    raise "Db." + call + ": this app keeps its data in MongoDB, through Mongoid, and has no SQL database"
  end

  def self.exec(sql)
    refuse("exec")
    nil
  end

  def self.exec_returning(sql)
    refuse("exec_returning")
    0
  end

  def self.prepare(sql)
    refuse("prepare")
    0
  end

  def self.prepare_uncached(sql)
    refuse("prepare_uncached")
    0
  end

  def self.prepare_marked(sql)
    refuse("prepare_marked")
    0
  end

  def self.prepare_plain(sql)
    refuse("prepare_plain")
    0
  end

  def self.step?(stmt)
    refuse("step?")
    false
  end

  def self.finalize(stmt)
    refuse("finalize")
    nil
  end

  def self.last_insert_rowid
    refuse("last_insert_rowid")
    0
  end

  def self.changes
    refuse("changes")
    0
  end

  def self.column_count(stmt)
    refuse("column_count")
    0
  end

  def self.column_name(stmt, i)
    refuse("column_name")
    ""
  end

  def self.column_int(stmt, i)
    refuse("column_int")
    0
  end

  def self.column_float(stmt, i)
    refuse("column_float")
    0.0
  end

  def self.column_text(stmt, i)
    refuse("column_text")
    ""
  end

  def self.column_binary(stmt, i)
    refuse("column_binary")
    ""
  end

  def self.column_value(stmt, i)
    refuse("column_value")
    nil
  end

  def self.column_int_opt(stmt, i)
    refuse("column_int_opt")
    nil
  end

  def self.column_float_opt(stmt, i)
    refuse("column_float_opt")
    nil
  end

  def self.column_text_opt(stmt, i)
    refuse("column_text_opt")
    nil
  end

  def self.column_bool_opt(stmt, i)
    refuse("column_bool_opt")
    nil
  end

  def self.column_binary_opt(stmt, i)
    refuse("column_binary_opt")
    nil
  end

  def self.bind_int(stmt, i, value)
    refuse("bind_int")
    nil
  end

  def self.bind_text(stmt, i, value)
    refuse("bind_text")
    nil
  end

  def self.bind_bool(stmt, i, value)
    refuse("bind_bool")
    nil
  end

  def self.bind_int_opt(stmt, i, value)
    refuse("bind_int_opt")
    nil
  end

  def self.bind_text_opt(stmt, i, value)
    refuse("bind_text_opt")
    nil
  end

  def self.bind_bool_opt(stmt, i, value)
    refuse("bind_bool_opt")
    nil
  end

  def self.escape_string(value)
    refuse("escape_string")
    ""
  end

  def self.escape_int(value)
    refuse("escape_int")
    ""
  end

  def self.escape_int_list(values)
    refuse("escape_int_list")
    ""
  end

  def self.escape_string_list(values)
    refuse("escape_string_list")
    ""
  end

  def self.escape_string_opt(value)
    refuse("escape_string_opt")
    ""
  end

  def self.escape_int_opt(value)
    refuse("escape_int_opt")
    ""
  end

  def self.escape_float_opt(value)
    refuse("escape_float_opt")
    ""
  end

  def self.escape_bool_opt(value)
    refuse("escape_bool_opt")
    ""
  end

  def self.escape_binary(value)
    refuse("escape_binary")
    ""
  end

  def self.escape_binary_opt(value)
    refuse("escape_binary_opt")
    ""
  end
end

# At the end, as the SQL ones have it: on Spinel nothing else loads what a time
# is parsed and written with.
require_relative "active_support_time_parsing"
