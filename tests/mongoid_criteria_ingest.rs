//! Mongoid's queries, each spelling of them, as the one the compiler reads
//! after ingest (`ingest::mongoid_criteria`) and the query it makes of that
//! (`lower::arel::document`).
//!
//! What each query asks the server for is Mongoid's own answer:
//! `mongoid_oracle/criteria.expected`, which `criteria.rb` beside it
//! records. No target runs one yet, so every call here is also an error.

use roundhouse::analyze::{Analyzer, diagnose};
use roundhouse::diagnostic::{DiagnosticKind, Severity};
use roundhouse::expr::{Expr, ExprNode, Literal};
use roundhouse::ingest::ingest_app_from_tree;
use roundhouse::lower::arel::{ColRef, ColumnSpec, CompareOp, Direction, DocumentQuery, Documents, Predicate, Value, try_build_document_query};
use roundhouse::{App, Symbol};

const RECORDED: &str = include_str!("mongoid_oracle/criteria.expected");

/// The document `criteria.rb` queries.
const FIELDS: &str = "  field :name, type: String\n  field :cargo, type: String\n  field :weight_tons, type: Integer\n  \
                      field :hazardous, type: Mongoid::Boolean\n  field :rate, type: Float\n  field :tags, type: Array\n  \
                      field :wb, as: :waybill, type: String\n";

fn app_with(model: &str, files: &[(&str, &str)]) -> App {
    let shipment = format!("class Shipment\n  include Mongoid::Document\n{FIELDS}{model}end\n");
    let config = [
        ("Gemfile", "gem \"rails\"\ngem \"mongoid\"\n"),
        ("config/mongoid.yml", "test:\n  clients:\n    default:\n      uri: mongodb://127.0.0.1:27017/test\n"),
        ("app/models/shipment.rb", shipment.as_str()),
    ];
    let tree = config.iter().chain(files).map(|(path, text)| ((*path).into(), text.as_bytes().to_vec())).collect();
    ingest_app_from_tree(tree).expect("ingest")
}

/// An app whose `Queries` has a method for each of `bodies`, `query_0` on.
fn app_of(bodies: &[&str]) -> App {
    let methods: String = bodies.iter().enumerate().map(|(i, body)| format!("  def query_{i}(given)\n    {body}\n  end\n")).collect();
    app_with("", &[("app/services/queries.rb", &format!("class Queries\n{methods}end\n"))])
}

fn body<'a>(app: &'a App, i: usize) -> &'a Expr {
    let queries = app.library_classes.iter().find(|c| c.name.0.as_str() == "Queries").expect("Queries");
    let name = format!("query_{i}");
    let method = queries.methods().find(|m| m.name.as_str() == name).expect("the method");
    &method.body
}

/// The errors about queries, by what each says.
fn refusals(mut app: App) -> Vec<String> {
    Analyzer::for_source(&app).analyze(&mut app);
    let found = diagnose(&app).into_iter().filter(|d| d.severity == Severity::Error);
    found
        .filter_map(|d| match d.kind {
            DiagnosticKind::Unsupported { construct, detail, .. } if construct.as_str() == "Mongoid query" => Some(detail),
            _ => None,
        })
        .collect()
}

/// The Ruby `expr` is, of the forms a query has.
fn ruby(expr: &Expr) -> String {
    let list = |all: &[Expr]| all.iter().map(ruby).collect::<Vec<_>>().join(", ");
    match &*expr.node {
        ExprNode::Lit { value } => match value {
            Literal::Nil => "nil".to_string(),
            Literal::Bool { value } => value.to_string(),
            Literal::Int { value } => value.to_string(),
            Literal::Float { value } => format!("{value:?}"),
            Literal::Str { value } => format!("{value:?}"),
            Literal::Sym { value } => format!(":{value}"),
            other => panic!("{other:?}"),
        },
        ExprNode::Array { elements, .. } => format!("[{}]", list(elements)),
        ExprNode::Hash { entries, kwargs } => {
            let pair = |(key, value): &(Expr, Expr)| match &*key.node {
                ExprNode::Lit { value: Literal::Sym { value: key } } => format!("{key}: {}", ruby(value)),
                _ => format!("{} => {}", ruby(key), ruby(value)),
            };
            let pairs = entries.iter().map(pair).collect::<Vec<_>>().join(", ");
            if *kwargs { pairs } else { format!("{{ {pairs} }}") }
        }
        ExprNode::Const { path } => path.iter().map(Symbol::as_str).collect::<Vec<_>>().join("::"),
        ExprNode::Var { name, .. } => name.to_string(),
        ExprNode::Ivar { name } => format!("@{}", name.as_str().trim_start_matches('@')),
        ExprNode::SelfRef => "self".to_string(),
        ExprNode::Lambda { body, .. } => ruby(body),
        ExprNode::Seq { exprs } => exprs.iter().map(ruby).collect::<Vec<_>>().join("; "),
        ExprNode::Assign { target: roundhouse::expr::LValue::Var { name, .. }, value } => format!("{name} = {}", ruby(value)),
        ExprNode::Assign { target: roundhouse::expr::LValue::Ivar { name }, value } => {
            format!("@{} = {}", name.as_str().trim_start_matches('@'), ruby(value))
        }
        ExprNode::Send { recv, method, args, .. } => {
            let recv = recv.as_ref().map(|recv| format!("{}.", ruby(recv))).unwrap_or_default();
            let args = if args.is_empty() { String::new() } else { format!("({})", list(args)) };
            format!("{recv}{method}{args}")
        }
        other => panic!("{other:?}"),
    }
}

/// Each of `bodies` as ingest leaves it.
fn ingested(bodies: &[&str]) -> Vec<String> {
    let app = app_of(bodies);
    (0..bodies.len()).map(|i| ruby(body(&app, i))).collect()
}

/// `query` as `criteria.rb` writes what Mongoid sent.
fn described(app: &App, query: &DocumentQuery) -> String {
    let select = &query.select;
    let columns = &app.schema.tables[&select.table.0].columns;
    let stored = |field: &ColRef| columns.iter().find(|c| c.name == field.column).expect("a field").name_in_database().to_string();
    let mut parts = vec![match &select.columns {
        ColumnSpec::Count => "count".to_string(),
        ColumnSpec::Distinct(field) => format!("distinct {}", stored(field)),
        _ => "find".to_string(),
    }];
    fn conditions(predicate: &Predicate, stored: &dyn Fn(&ColRef) -> String, out: &mut Vec<String>) {
        let one = |field: &ColRef, operator: &str, value: &Value| {
            let Value::Field { expr } = value else { panic!("{value:?}") };
            format!("{} {operator} {}", stored(field), ruby(expr))
        };
        out.push(match predicate {
            Predicate::And(left, right) => {
                conditions(left, stored, out);
                return conditions(right, stored, out);
            }
            Predicate::Eq(field, value) => one(field, "=", value),
            Predicate::In(field, value) => one(field, "$in", value),
            Predicate::NotIn(field, value) => one(field, "$nin", value),
            Predicate::Compare { op, col, value } => {
                let operator = match op {
                    CompareOp::Gt => "$gt",
                    CompareOp::Gte => "$gte",
                    CompareOp::Lt => "$lt",
                    CompareOp::Lte => "$lte",
                    CompareOp::Ne => "$ne",
                };
                one(col, operator, value)
            }
            other => panic!("{other:?}"),
        });
    }
    if let Some(predicate) = &select.conditions {
        let mut all = Vec::new();
        conditions(predicate, &stored, &mut all);
        parts.push(format!("where {}", all.join(" and ")));
    }
    // Mongoid sends neither a sort, a skip nor a limit with these, whatever the chain asked for.
    if matches!(select.columns, ColumnSpec::Count | ColumnSpec::Distinct(_)) {
        return parts.join("; ");
    }
    if !select.orders.is_empty() {
        let way = |direction| if direction == Direction::Asc { 1 } else { -1 };
        let orders: Vec<_> = select.orders.iter().map(|o| format!("{} {}", stored(&o.column), way(o.direction))).collect();
        parts.push(format!("sort {}", orders.join(", ")));
    }
    parts.extend(query.skip.map(|n| format!("skip {}", n.0)));
    parts.extend(select.limit.map(|n| format!("limit {}", n.0)));
    match &select.columns {
        ColumnSpec::Exists => parts.push("read _id".to_string()),
        ColumnSpec::Pluck(field) => parts.push(format!("read {}", stored(field))),
        ColumnSpec::Named(fields) => parts.push(format!("read {}", fields.iter().map(stored).collect::<Vec<_>>().join(", "))),
        _ => {}
    }
    if query.raises {
        parts.push("or raises".to_string());
    }
    parts.join("; ")
}

/// Mongoid joins the conditions on one field, wherever the source has them, so their order is not the source's.
fn unordered(command: &str) -> String {
    let parts = command.split("; ").map(|part| match part.strip_prefix("where ") {
        Some(conditions) => {
            let mut conditions: Vec<&str> = conditions.split(" and ").collect();
            conditions.sort_unstable();
            format!("where {}", conditions.join(" and "))
        }
        None => part.to_string(),
    });
    parts.collect::<Vec<_>>().join("; ")
}

fn recorded() -> Vec<(&'static str, &'static str)> {
    let lines: Vec<&str> = RECORDED.lines().collect();
    lines.chunks(2).map(|pair| (pair[0], pair[1].trim_start())).collect()
}

#[test]
fn every_spelling_makes_the_query_mongoid_sends() {
    let recorded = recorded();
    assert!(recorded.len() > 90, "{}", recorded.len());
    let app = app_of(&recorded.iter().map(|(query, _)| *query).collect::<Vec<_>>());
    let documents = Documents::of(&app);
    let mut wrong = Vec::new();
    for (i, (source, sent)) in recorded.iter().enumerate() {
        let body = body(&app, i);
        let built = match try_build_document_query(body, &documents, None) {
            Some((query, owner)) => {
                assert_eq!(owner.0.as_str(), "Shipment");
                let one = source.contains(".find") || source.ends_with(".first") || source.ends_with(".last");
                assert_eq!(query.select.single_record, one, "{source}");
                described(&app, &query)
            }
            None => format!("no query, of {}", ruby(body)),
        };
        if unordered(&built) != unordered(sent) {
            wrong.push(format!("{source}\n  Mongoid: {sent}\n  built:   {built}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn query_of(source: &str) -> DocumentQuery {
    let app = app_of(&[source]);
    try_build_document_query(body(&app, 0), &Documents::of(&app), None).expect("a query").0
}

/// ActiveRecord's `where(id: [1, 2])` is `IN`. Mongoid's asks for the list itself, and only `in`, `any_in` and `$in` for
/// what is in it, an empty list included.
#[test]
fn a_list_in_where_is_the_value_itself() {
    let value = |value: &Value| match value {
        Value::Field { expr } => ruby(expr),
        other => panic!("{other:?}"),
    };
    for (source, list) in [("Shipment.where(id: [\"a\"])", "[\"a\"]"), ("Shipment.where(weight_tons: [10, 20])", "[10, 20]"), ("Shipment.where(tags: [])", "[]")] {
        let Some(Predicate::Eq(_, found)) = query_of(source).select.conditions else { panic!("{source}: not Eq") };
        assert_eq!(value(&found), list, "{source}");
    }
    for source in ["Shipment.in(name: [])", "Shipment.any_in(name: [])", "Shipment.where(:name.in => [])", "Shipment.where(name: { \"$in\" => [] })"] {
        let Some(Predicate::In(_, found)) = query_of(source).select.conditions else { panic!("{source}: not In") };
        assert_eq!(value(&found), "[]", "{source}");
    }
}

/// `{tons: 10, $and: [{tons: 20}]}`, and `{tons: {$gt: 10, $lt: 30}}`.
#[test]
fn two_conditions_on_one_field_are_both_kept() {
    let Some(Predicate::And(left, right)) = query_of("Shipment.where(weight_tons: 10).where(weight_tons: 20)").select.conditions else {
        panic!("not both")
    };
    assert!(matches!((&*left, &*right), (Predicate::Eq(..), Predicate::Eq(..))), "{left:?} {right:?}");
    for source in ["Shipment.gt(weight_tons: 10).lt(weight_tons: 30)", "Shipment.where(:weight_tons.gt => 10, :weight_tons.lt => 30)"] {
        let Some(Predicate::And(left, right)) = query_of(source).select.conditions else { panic!("{source}: not both") };
        let ops = (&*left, &*right);
        assert!(matches!(ops, (Predicate::Compare { op: CompareOp::Gt, .. }, Predicate::Compare { op: CompareOp::Lt, .. })), "{source}: {ops:?}");
    }
}

/// What the visitor drops for `count` and `distinct`, and what `first`, `last` and `exists?` keep of a chain.
#[test]
fn a_query_has_the_sort_skip_and_limit_of_its_chain() {
    for (last, limit) in [("count", 5), ("distinct(:name)", 5), ("pluck(:name)", 5), ("first", 1), ("last", 1), ("exists?", 1)] {
        let query = query_of(&format!("Shipment.order(rate: 1).skip(2).limit(5).{last}"));
        assert_eq!(query.skip.map(|n| n.0), Some(2), "{last}");
        assert_eq!(query.select.orders.len(), 1, "{last}");
        assert_eq!(query.select.limit.map(|n| n.0), Some(limit), "{last}");
    }
}

/// The queries documents-design.md §2.1 lists. Each is in the recording, by every name it has.
#[test]
fn the_recording_has_every_query_in_scope() {
    let recorded = recorded();
    let has = |text: String| recorded.iter().any(|(query, _)| query.contains(&text) || query.ends_with(text.trim_end_matches('(')));
    for method in ["all", "find", "find_by", "where", "order", "order_by", "limit", "skip", "first", "last", "count", "exists?", "pluck", "distinct"] {
        assert!(has(format!(".{method}(")), "{method}");
    }
    for operator in ["gt", "gte", "lt", "lte", "ne", "in", "nin"] {
        for spelling in [format!("(:weight_tons.{operator} =>"), format!("{{ \"${operator}\" =>"), format!("Shipment.{operator}(")] {
            assert!(has(spelling.replace(":weight_tons", if operator.contains("in") { ":name" } else { ":weight_tons" })), "{spelling}");
        }
    }
}

#[test]
fn each_spelling_is_rewritten_into_one() {
    for (source, rewritten) in [
        ("Shipment.order_by(name: 1, rate: -1)", "Shipment.order(name: :asc, rate: :desc)"),
        ("Shipment.order(\"name desc\")", "Shipment.order(name: :desc)"),
        // A field named again keeps its place and takes the later direction.
        ("Shipment.order_by(\"rate asc, name asc, rate desc\")", "Shipment.order(rate: :desc, name: :asc)"),
        ("Shipment.skip(2)", "Shipment.offset(2)"),
        ("Shipment.find_by(name: \"x\")", "Shipment.find_by!(name: \"x\")"),
        ("Shipment.where(:rate.gt => 1.5, name: \"x\")", "Shipment.where(rate: { \"$gt\" => 1.5 }, name: \"x\")"),
        ("Shipment.where(rate: { \"$gt\": 1, \"$lt\": 2 })", "Shipment.where(rate: { \"$gt\" => 1, \"$lt\" => 2 })"),
        ("Shipment.gt(rate: given)", "Shipment.where(rate: { \"$gt\" => given })"),
        ("Shipment.in(name: given)", "Shipment.where(name: { \"$in\" => [given].flatten(1) })"),
        ("Shipment.nin(name: \"x\")", "Shipment.where(name: { \"$nin\" => [\"x\"] })"),
        ("Shipment.distinct(:name)", "Shipment.distinct.pluck(:name)"),
        ("Shipment.where(name: \"x\").order_by(name: 1).skip(1).limit(2)", "Shipment.where(name: \"x\").order(name: :asc).offset(1).limit(2)"),
        // Already the one spelling.
        ("Shipment.where(name: \"x\").order(name: :asc).limit(2)", "Shipment.where(name: \"x\").order(name: :asc).limit(2)"),
    ] {
        assert_eq!(ingested(&[source]), [rewritten], "{source}");
    }
}

#[test]
fn a_criteria_is_followed_through_variables_scopes_and_self() {
    let found = ingested(&[
        "all = Shipment.all; all = all.skip(1); all.find_by(name: \"x\")",
        "@all = Shipment.where(name: \"x\"); @all.skip(1)",
        "Shipment.heavy.skip(1)",
        "::Shipment.skip(1)",
        // A parameter may hold anything: only what nothing but a criteria answers is rewritten.
        "given.order_by(name: 1)",
        "given.gt(rate: 1)",
        "given.where(:rate.gt => 1)",
        "given.skip(1)",
        "given.find_by(name: \"x\")",
        "all = Shipment.all; all = given; all.skip(1)",
    ]);
    assert_eq!(found[0], "all = Shipment.all; all = all.offset(1); all.find_by!(name: \"x\")");
    assert_eq!(found[1], "@all = Shipment.where(name: \"x\"); @all.offset(1)");
    // No scope `heavy` here, so what it answers is not known.
    assert_eq!(found[2], "Shipment.heavy.skip(1)");
    assert_eq!(found[3].trim_start_matches("::"), "Shipment.offset(1)");
    assert_eq!(found[4], "given.order(name: :asc)");
    assert_eq!(found[5], "given.where(rate: { \"$gt\" => 1 })");
    assert_eq!(found[6], "given.where(rate: { \"$gt\" => 1 })");
    assert_eq!(found[7], "given.skip(1)");
    assert_eq!(found[8], "given.find_by(name: \"x\")");
    assert_eq!(found[9], "all = Shipment.all; all = given; all.skip(1)");
}

#[test]
fn a_documents_own_scopes_and_methods_are_rewritten() {
    let model = "  scope :heavy, -> { where(:weight_tons.gt => 100).order_by(name: 1) }\n  def self.second_page = heavy.skip(10)\n  \
                 def self.dear = gt(rate: 5)\n  def twin = self.class.where(name: name)\n  def self.skip(n) = n\n  def self.passed = skip(1)\n  \
                 def lost = find_by(name: name)\n";
    let service = "class Queries\n  def query_0 = Shipment.heavy.find_by(name: \"x\")\nend\n";
    let app = app_with(model, &[("app/services/queries.rb", service)]);
    let shipment = &app.models[0];
    let scope = shipment.scopes().next().expect("the scope");
    assert_eq!(ruby(&scope.body), "where(weight_tons: { \"$gt\" => 100 }).order(name: :asc)");
    let method = |name: &str| ruby(&shipment.methods().find(|m| m.name.as_str() == name).expect("the method").body);
    // `skip` is a method of the document's own here, which its criteria answer to as well.
    assert_eq!(method("second_page"), "heavy.skip(10)");
    assert_eq!(method("dear"), "where(rate: { \"$gt\" => 5 })");
    assert_eq!(method("passed"), "skip(1)");
    // `self` is a record here, not its class.
    assert_eq!(method("lost"), "find_by(name: name)");
    assert_eq!(ruby(body(&app, 0)), "Shipment.heavy.find_by!(name: \"x\")");
}

/// A document is found by its short name from the module both are in, as Ruby finds it.
#[test]
fn a_document_in_a_module_is_found_from_inside_it() {
    let fleet = "module Fleet\n  class Crate\n    include Mongoid::Document\n    field :name, type: String\n  end\nend\n";
    let inside = "module Fleet\n  class Loader\n    def load = Crate.skip(1)\n  end\nend\n";
    let outside = "class Queries\n  def query_0 = Crate.skip(1)\n  def query_1 = Fleet::Crate.skip(1)\nend\n";
    let app = app_with("", &[("app/models/fleet/crate.rb", fleet), ("app/services/fleet/loader.rb", inside), ("app/services/queries.rb", outside)]);
    let loader = app.library_classes.iter().find(|c| c.name.0.as_str() == "Fleet::Loader").expect("Fleet::Loader");
    assert_eq!(ruby(&loader.methods().next().expect("load").body), "Crate.offset(1)");
    assert_eq!(ruby(body(&app, 0)), "Crate.skip(1)");
    assert_eq!(ruby(body(&app, 1)), "Fleet::Crate.offset(1)");
}

#[test]
fn views_and_tests_are_rewritten() {
    let view = "<% Shipment.order_by(name: 1).each do |shipment| %><%= shipment.name %><% end %>\n";
    let test = "require \"test_helper\"\nclass ShipmentTest < ActiveSupport::TestCase\n  test \"skips\" do\n    assert_empty Shipment.skip(1).to_a\n  end\nend\n";
    let app = app_with("", &[("app/views/shipments/index.html.erb", view), ("test/models/shipment_test.rb", test)]);
    fn calls(expr: &Expr, out: &mut Vec<String>) {
        if let ExprNode::Send { method, .. } = &*expr.node {
            out.push(method.to_string());
        }
        expr.node.for_each_child(&mut |child| calls(child, out));
    }
    let mut found = Vec::new();
    calls(&app.views[0].body, &mut found);
    calls(&app.test_modules[0].tests[0].body, &mut found);
    assert!(found.iter().any(|m| m == "order") && found.iter().any(|m| m == "offset"), "{found:?}");
    assert!(!found.iter().any(|m| m == "order_by" || m == "skip"), "{found:?}");
    assert_eq!(refusals(app), Vec::<String>::new());
}

/// The ruby and spinel targets run each query in scope. One whose answer is no list, or is asked what only a criteria
/// answers, is an error, one for each call.
#[test]
fn a_query_read_in_full_is_no_error() {
    for (query, _) in recorded() {
        assert_eq!(refusals(app_of(&[query])), Vec::<String>::new(), "{query}");
    }
    for query in [
        "Shipment.where(name: 1..2).order_by(name: 1).to_a",
        "given = Shipment.where(name: \"x\").to_a\n    Shipment.where(name: given.first).unknown",
    ] {
        assert!(!refusals(app_of(&[query])).is_empty(), "{query}");
    }
}

#[test]
fn anything_else_in_a_criteria_chain_is_refused_by_name() {
    for (query, says) in [
        ("Shipment.any_of({ name: \"x\" }, { name: \"y\" })", "`any_of` of Shipment: it is not modeled"),
        ("Shipment.where(name: \"x\").or(name: \"y\")", "`or` of Shipment: it is not modeled"),
        ("Shipment.where(name: \"x\").sum(:rate)", "`sum` of Shipment: it is not modeled"),
        ("Shipment.where(name: \"x\").delete_all", "`delete_all` of Shipment: it is not modeled"),
        ("Shipment.delete_all", "`delete_all` of Shipment: it is not modeled"),
        ("Shipment.destroy_all", "`destroy_all` of Shipment: it is not modeled"),
        ("Shipment.update_all(name: \"x\")", "`update_all` of Shipment: it is not modeled"),
        ("Shipment.where(name: \"x\").reload", "`reload` of Shipment: it is not modeled"),
        ("Shipment.asc(:name)", "`asc` of Shipment: it is not modeled"),
        ("Shipment.joins(:port)", "`joins` of Shipment: it is not modeled"),
        ("Shipment.none_of({ name: \"x\" })", "`none_of` of Shipment: it is not modeled"),
        ("Shipment.includes(:port)", "`includes` names `port`, which is no relation of Shipment that is modeled"),
        ("Shipment.where(name: \"x\").first!", "`first!` of Shipment: it is not modeled"),
        ("Shipment.take", "`take` of Shipment: it is not modeled"),
        ("Shipment.where(:name.exists => true)", "`where` of Shipment: the operator `exists` is not modeled"),
        ("Shipment.where(name: { \"$regex\" => \"x\" })", "`where` of Shipment: the operator `$regex` is not modeled"),
        ("Shipment.where(name: /x/)", "`where` of Shipment: a Range or a Regexp for `name` is not modeled"),
        ("Shipment.where(rate: 1..3)", "`where` of Shipment: a Range or a Regexp for `rate` is not modeled"),
        ("Shipment.where(\"tags.0\" => \"x\")", "`where` of Shipment: `tags.0` is not the name of a field: a path into a value and a top-level operator are not modeled"),
        ("Shipment.where(\"$or\" => [{ name: \"x\" }])", "`where` of Shipment: `$or` is not the name of a field: a path into a value and a top-level operator are not modeled"),
        ("Shipment.where([given])", "`where` of Shipment: its conditions are not written out"),
        ("Shipment.where(:rate.gt => 1, rate: 2)", "`where` of Shipment: `rate` has two conditions in one call"),
        ("Shipment.where(:name.in => \"x\")", "`where` of Shipment: `$in` compares with an Array"),
        ("Shipment.in(rate: 1..3)", "`in` of Shipment: what `$in` compares with is not modeled"),
        ("Shipment.order_by(given)", "`order_by` of Shipment: its fields and directions are not written out"),
        ("Shipment.order(:name)", "`order` of Shipment: its fields and directions are not written out"),
        ("Shipment.order_by(name: given)", "`order_by` of Shipment: a direction is not a literal"),
        ("Shipment.order_by(\"name\")", "`order_by` of Shipment: `name` is not a field and a direction"),
        ("Shipment.find([\"a\", \"b\"])", "`find` of Shipment: only one id is modeled"),
        ("Shipment.find_by(name: \"x\") { |found| found }", "`find_by` of Shipment: its block is not modeled"),
        ("Shipment.pluck(\"tags.0\")", "`pluck` of Shipment: `tags.0` is not the name of a field: a path into a value and a top-level operator are not modeled"),
        ("Shipment.exists?(false)", "`exists?` of Shipment: it asks for no document"),
    ] {
        let found = refusals(app_of(&[query]));
        assert!(found.iter().any(|f| f == says), "{query}: {found:?}");
    }
}

/// What is known only as the program runs: a limit, conditions, and a criteria that a variable or a method holds.
#[test]
fn a_query_put_together_as_the_program_runs_is_no_error() {
    for query in [
        "Shipment.where(name: \"x\").order_by(name: 1).limit(given)",
        "Shipment.where(given)",
        "given = Shipment.limit(2)\n    given.size",
        "found = Shipment.all\n    found = found.where(name: \"x\") if given\n    found.order_by(name: 1).to_a",
    ] {
        assert_eq!(refusals(app_of(&[query])), Vec::<String>::new(), "{query}");
    }
    // Every other use of it would be wrong.
    let mixed = refusals(app_of(&["found = Shipment.where(name: \"x\")\n    found = [1] if given\n    found.where(name: \"y\")"]));
    assert!(mixed.iter().any(|f| f.contains("a variable is a criteria in one place and something else here")), "{mixed:?}");
    // And the rest of the app's are not reported with it.
    let beside = refusals(app_of(&["found = Shipment.where(name: \"x\")\n    found = [1] if given\n    found.where(name: \"y\")", "Shipment.where(name: \"z\").count"]));
    assert_eq!(beside, mixed);
}

/// By its type after analysis, where ingest left the call as it was written.
#[test]
fn a_query_ingest_did_not_know_is_read_by_its_type() {
    let app = app_with("  def self.every = all\n", &[("app/services/queries.rb", "class Queries\n  def query_0 = Shipment.every.skip(1)\nend\n")]);
    assert_eq!(ruby(body(&app, 0)), "Shipment.every.skip(1)");
    assert_eq!(refusals(app), Vec::<String>::new());
}

/// Neither Ruby's own loops nor a method the app gives the class.
#[test]
fn what_is_not_a_query_is_not_refused() {
    for body in ["Shipment.all.map { |s| s.name }", "Shipment.all.sum { |s| s.rate }", "[3, 1].min", "given.skip(1)", "Shipment.all.each { |s| s }"] {
        assert_eq!(refusals(app_of(&[body])), Vec::<String>::new(), "{body}");
    }
    // SQL has an error of its own, and only that one.
    assert_eq!(refusals(app_of(&["Shipment.where(\"name = 'x'\")"])), Vec::<String>::new());
    let found = refusals(app_with("  def self.sum(of) = of\n  def self.total = sum(1)\n", &[]));
    assert_eq!(found, Vec::<String>::new());
}

/// The emit of both targets takes every query there is, and makes SQL of none.
#[test]
fn no_query_is_emitted_as_sql() {
    let bodies: String = recorded().iter().enumerate().map(|(i, (query, _))| format!("  def query_{i}\n    {query}\n  end\n")).collect();
    let service = format!("class Queries\n{bodies}end\n");
    let scope = "  scope :heavy, -> { where(:weight_tons.gt => 100).order_by(name: 1) }\n  def self.next_page = heavy.skip(10).limit(5)\n";
    let shipment = format!("class Shipment\n  include Mongoid::Document\n{FIELDS}{scope}end\n");
    let controller = "class ShipmentsController < ApplicationController\n  def index\n    @shipments = Shipment.where(:rate.gt => 1).order_by(name: 1)\n    \
                      @first = Shipment.find_by(name: params[:name])\n    head :ok\n  end\nend\n";
    let dir = std::env::temp_dir().join(format!("mongoid-criteria-{}", std::process::id()));
    for (path, text) in [
        ("Gemfile", "gem \"rails\"\ngem \"mongoid\"\n"),
        ("config/mongoid.yml", "test:\n  clients:\n    default:\n      uri: mongodb://127.0.0.1:27017/test\n"),
        ("config/routes.rb", "Rails.application.routes.draw do\n  resources :shipments, only: [:index]\nend\n"),
        ("app/controllers/application_controller.rb", "class ApplicationController < ActionController::Base\nend\n"),
        ("app/controllers/shipments_controller.rb", controller),
        ("app/models/shipment.rb", &shipment),
        ("app/services/queries.rb", &service),
    ] {
        let path = dir.join("app").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).expect("a source directory");
        std::fs::write(path, text).expect("a source file");
    }
    for target in ["ruby", "spinel"] {
        let out = dir.join(target);
        let run = std::process::Command::new(env!("CARGO_BIN_EXE_roundhouse"))
            .args(["--target", target, "--allow-unsupported", "-o"])
            .args([&out, &dir.join("app")])
            .output()
            .expect("run roundhouse");
        assert!(run.status.success(), "{target}: {}", String::from_utf8_lossy(&run.stderr));
        for path in ["app/models/shipment.rb", "app/models/queries.rb", "app/controllers/shipments_controller.rb"] {
            let text = std::fs::read_to_string(out.join(path)).unwrap_or_else(|e| panic!("{target} {path}: {e}"));
            assert!(!text.contains("SELECT") && !text.contains("Db."), "{target} {path}:\n{text}");
        }
    }
    std::fs::remove_dir_all(&dir).expect("remove the trees");
}

/// Chains known only as the program runs, which are `lower::document_criteria`'s: no query is made of part of one.
#[test]
fn a_chain_not_known_in_full_makes_no_query() {
    let bodies = [
        "given.where(name: \"x\")", "Shipment.limit(given)", "Shipment.limit(0)", "Shipment.skip(-1)", "Shipment.where(port: 1)",
        "Shipment.first.where(name: \"x\")", "Shipment.pluck(:name).first", "Shipment.any_of(name: \"x\").limit(1)", "Shipment",
    ];
    let app = app_of(&bodies);
    let documents = Documents::of(&app);
    for (i, source) in bodies.iter().enumerate() {
        let built = try_build_document_query(body(&app, i), &documents, None);
        assert!(built.is_none(), "{source}: {built:?}");
    }
}

/// Nor is one made where the class itself says otherwise: a scope every query has, or a method of a query's name.
#[test]
fn a_class_with_its_own_answer_makes_no_query() {
    for (model, made) in [("", true), ("  default_scope -> { where(name: \"x\") }\n", false), ("  def self.first = nil\n", false)] {
        let mut app = app_with(model, &[("app/services/queries.rb", "class Queries\n  def query_0 = Shipment.first\nend\n")]);
        Analyzer::for_source(&app).analyze(&mut app);
        let built = try_build_document_query(body(&app, 0), &Documents::of(&app), None);
        assert_eq!(built.is_some(), made, "{model}: {built:?}");
    }
}

/// Nor has a model with a table, in an app that has documents too.
#[test]
fn an_activerecord_model_beside_a_document_is_left_alone() {
    let app = app_with(
        "",
        &[
            ("db/schema.rb", "ActiveRecord::Schema[8.0].define(version: 1) do\n  create_table \"depots\", force: :cascade do |t|\n    t.string \"name\"\n  end\nend\n"),
            ("app/models/depot.rb", "class Depot < ApplicationRecord\nend\n"),
            ("app/services/queries.rb", "class Queries\n  def query_0 = Depot.find_by(name: \"x\")\n  def query_1 = Shipment.find_by(name: \"x\")\nend\n"),
        ],
    );
    assert_eq!(ruby(body(&app, 0)), "Depot.find_by(name: \"x\")");
    assert_eq!(ruby(body(&app, 1)), "Shipment.find_by!(name: \"x\")");
}

/// An app with tables has none of this: `find_by` answers nil there, and a Symbol has no `gt`.
#[test]
fn an_activerecord_app_is_left_alone() {
    let files = [
        ("Gemfile", "gem \"rails\"\n"),
        ("db/schema.rb", "ActiveRecord::Schema[8.0].define(version: 1) do\n  create_table \"shipments\", force: :cascade do |t|\n    t.string \"name\"\n  end\nend\n"),
        ("app/models/shipment.rb", "class Shipment < ApplicationRecord\nend\n"),
        ("app/services/queries.rb", "class Queries\n  def query_0 = Shipment.find_by(name: \"x\")\n  def query_1 = Shipment.order(:name).distinct\nend\n"),
    ];
    let mut app = ingest_app_from_tree(files.iter().map(|(p, t)| ((*p).into(), t.as_bytes().to_vec())).collect()).expect("ingest");
    assert_eq!(ruby(body(&app, 0)), "Shipment.find_by(name: \"x\")");
    assert_eq!(ruby(body(&app, 1)), "Shipment.order(:name).distinct");
    let mut analyzer = Analyzer::for_source(&app);
    analyzer.analyze(&mut app);
    assert!(try_build_document_query(body(&app, 0), &Documents::of(&app), None).is_none());
    assert_eq!(refusals(app), Vec::<String>::new());
}
