# Mongoid

An app that keeps its data in MongoDB through
[Mongoid](https://www.mongodb.com/docs/mongoid/current/) builds for the **ruby**
and **spinel** targets. Every other target refuses a document model. The
behavior copied is that of Mongoid 9.1.1, recorded from the gem itself
(`tests/mongoid_oracle/`), and no tree contains the gem: the emitted app talks
to the server through the driver, `mongo` on ruby and
[spinel-mongo](https://github.com/baron-hines/spinel-mongo) on spinel.

An app is read this way when its `Gemfile.lock` (or `Gemfile`) has `mongoid`
and it has a `config/mongoid.yml`. What isn't supported stops the build with an
error that names it, but for the few writes [below](#what-is-an-error) that
raise when they are called.

## What runs

| Area | Supported |
|---|---|
| Documents | One class per file that includes `Mongoid::Document`, with `Mongoid::Timestamps` (or `Created`, `Updated`) and `store_in collection:` |
| Fields | `String`, `Integer`, `Float`, `BigDecimal`, `Mongoid::Boolean`, `Date`, `Time`, `DateTime`, `BSON::ObjectId`, `Array`, `Hash`, with Mongoid's casts; `as:`, and a `default:` that is a literal or a lambda. The key is always an ObjectId |
| Writing | `new`, `create`, `save`, `update`, `update_attribute`, `remove_attribute`, `delete`, `destroy`, `reload`. An update sends only what changed |
| Model behavior | Validations, `uniqueness:` included, `before_*` and `after_*` callbacks, an `around_save` that always yields, change tracking, `has_secure_password` |
| Queries | `where`, `gt`, `gte`, `lt`, `lte`, `ne`, `in`, `nin`, `order_by`, `limit`, `skip`, `find`, `find_by`, `first`, `last`, `count`, `exists?`, `pluck`, `distinct`, and the same operators in Mongoid's other spellings (`:age.gt => 18`) |
| Queries built as the app runs | Scopes, `default_scope`, class methods called on a query, a query kept in a variable, conditions that are not literals |
| Pages and JSON | `to_param`, `dom_id`, `form_with`, `link_to`, `as_json`, cache keys; an unknown or malformed id answers 404 |
| The server | `Model.collection` is the driver's own collection. `Mongoid.purge!` and `Mongoid.truncate!` |

A condition that comes from a request is never read as a query operator: it is
cast to its field's type, and it may name only fields the model declares.

## Configuration

`config/mongoid.yml` is read when the app is built, so it can't run Ruby. A
value may be text around these, which the emitted app reads when it boots:

- `ENV["NAME"]`, `ENV.fetch("NAME")`
- `ENV.fetch("NAME", "default")`, `ENV["NAME"] || "default"`
- `Rails.env`

The default client of each environment is a `uri:` that names a database, or
`hosts:` with a `database:`. Of the other settings, `read:` with `mode:
:primary` is allowed, and `max_pool_size:` beside `hosts:`. On spinel the driver
has one connection per process and no TLS yet, and what it would ignore in a
URI is an error.

`config/initializers/mongoid.rb` is not run. `check` lists it as an initializer
nothing consumed.

## What is an error

- **Relations:** `belongs_to`, `has_many`, `embeds_many` and the rest.
- **Inheritance** from a document, and two documents in one collection.
- **Indexes, transactions, sessions and `with`.** Aggregation is only what the
  driver's collection offers.
- **Writes to every match:** `delete_all`, `destroy_all`, `update_all`.
- **Atomic operators:** `inc`, `set`, `unset`, `push` and the rest.
- **Other query methods:** `or`, `any_of`, `not`, `find_or_create_by`, `only`,
  `sum`, `min`, `max` and more. `UNMODELED` in `src/lower/document_queries.rs`
  is the full list.
- **Fields** with no `type:`, with `localize:`, or of a type not listed above.
- **Callbacks:** `after_find`, and every `around_*` but the `around_save` above.
- **An ActiveRecord model in the same app.**

These build, and raise when they are called: `touch`, `toggle`, `increment!`,
`update_column`, `update_columns` and `update_attribute!`.

`roundhouse check` has no target, so for each document it also reports that only
ruby and spinel keep it. That one error is not a gap in the app.

## Where it lives

| Step | Source |
|---|---|
| A document's fields become a table and a `Model` with `storage: Document` | `src/ingest/mongoid_model.rs` |
| Mongoid's query spellings become the one dialect the compiler reads | `src/ingest/mongoid_criteria.rs` |
| `config/mongoid.yml` | `src/ingest/mongoid_yml.rs` |
| Constructor, accessors and casts | `src/lower/document_accessors.rs` |
| The record as a BSON document, and back | `src/lower/mongoid_codec.rs` |
| A query written out in one expression | `src/lower/document_queries.rs`, `src/lower/arel/document_visitor.rs` |
| A query built as the app runs, by a generated `<Model>Criteria` | `src/lower/document_criteria.rs` |
| What is refused | `src/lower/documents.rs` |
| The runtime both targets share | `runtime/ruby/mongoid/` |

The tests are `tests/mongoid_*.rs`. Those ending in `_mongo_runtime` need a
server, named by `ROUNDHOUSE_MONGO_TEST_URL`; without one they are skipped.
