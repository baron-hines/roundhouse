# One method for each model: compiled, a value of several classes is slow.
def problems(valid, errors)
  valid ? "valid" : errors.to_a.inspect
end

def parcel(given)
  doc = Parcel.new(given)
  problems(doc.valid?, doc.errors)
end

def gauge(doc)
  problems(doc.valid?, doc.errors)
end

def sheet(given)
  doc = Sheet.new(given)
  problems(doc.valid?, doc.errors)
end

def times(value)
  moment = attempt { stored(MomentCast.new(v: value).attributes["v"]) }
  stamp = attempt { stored(StampCast.new(v: value).attributes["v"]) }
  moment + " " + stamp + " " + attempt { stored(DayCast.new(v: value).attributes["v"]) }
end

puts "== validations"
FULL = { name: "a", due: "2026-12-30", at: "2026-12-30", day: "2026-12-30", amount: "2.5", tons: 1, rate: 1.5, sealed: false, tags: [1], extra: { a: 1 }, ref: HEX }
puts "all given: " + parcel(FULL)
puts "none given: " + parcel({})
puts "all blank: " + parcel(name: " ", tags: [], extra: {}, due: "", at: "", day: "", amount: "", tons: "", rate: "", ref: "")
puts "unreadable: " + parcel(FULL.merge(due: "Monday", tons: "abc"))
puts "zero: " + parcel(FULL.merge(amount: 0, tons: 0, rate: 0))
good = { amount: "2.5" }
puts "a decimal: " + gauge(Gauge.new(good))
puts "a decimal, too small: " + gauge(Gauge.new(amount: "2.49"))
puts "a BigDecimal: " + gauge(Gauge.new(amount: BigDecimal("2.5")))
puts "a BigDecimal, too small: " + gauge(Gauge.new(amount: BigDecimal("2.49"))) + " " + gauge(Gauge.new(amount: BSON::Decimal128.new("2.49")))
puts "no decimal: " + gauge(Gauge.new)
puts "no decimal, given nil: " + gauge(Gauge.new(amount: nil))
["abc", "12abc", "", " 12 ", "12", "12.7", "1e3", "0x1f", 1, 5, 5.5, true, [], nil].each do |v|
  puts "tons " + v.inspect + ": " + gauge(Gauge.new(good.merge(tons: v)))
end
["abc", "", "11", "9.5", 10, nil].each { |v| puts "rate " + v.inspect + ": " + gauge(Gauge.new(good.merge(rate: v))) }
["abc", "1.5", 3].each { |v| puts "name " + v.inspect + ": " + gauge(Gauge.new(good.merge(name: v))) }
puts "a time is a number: " + gauge(Gauge.new(good.merge(due: Time.utc(2026, 1, 2))))
puts "a copy is checked: " + gauge(Gauge.new(good).dup) + " " + gauge(Gauge.new(amount: "1", limit: 11).dup)
puts "a default is checked: " + gauge(Gauge.new(good.merge(limit: 11)))
g = Gauge.new(good.merge(tons: "abc"))
g.tons = 4
puts "assigned again: " + gauge(g)
g.assign_attributes(tons: "x")
puts "and by assign_attributes: " + gauge(g)
g["rate"] = "x"
puts "and by []=: " + gauge(g)
fine = { name: "abc", state: "open", agreed: true }
puts "sheet: " + sheet(fine)
[{ name: "a" }, { name: "abcde" }, { name: "AB" }, { name: nil }, { name_confirmation: "abd" }, { state: "shut" }, { state: "x" }, { state: nil }, { level: "2" }, { level: 3 },
 { price: "2.5" }, { price: 1 }, { agreed: false }, { agreed: nil }, { agreed: "1" }, { tags: [] }, { tags: [1] }, { extra: { a: 1, b: 2 } }, { extra: {} }, { closed: "2026-01-02" }, { closed: "" }].each do |v|
  puts "sheet " + v.inspect + ": " + sheet(fine.merge(v))
end

puts "== decimals"
["100", "1.0", "0", "-0", "1e30", "2.50", "120.0", "0.1", "1e-7", "-12.5", "NaN", "Infinity", "-Infinity"].each do |text|
  d = BigDecimal(text)
  puts text + ": " + stored(ExactCast.new(v: d).attributes["v"]) + " " + stored(ListCast.new(v: [d]).attributes["v"]) + " " + stored(TableCast.new(v: { a: d }).attributes["v"])
end
puts "of text: " + stored(ExactCast.new(v: "100").attributes["v"]) + " " + stored(ExactCast.new(v: "1.0").attributes["v"])
puts "read: " + shown(ExactCast.new(v: BigDecimal("100")).v)

puts "== dup and clone"
t = Tally.new(name: "a", list: ["x".dup, [1], { "k" => "v".dup }], extra: { a: { b: ["y"] } }, fixed: 8)
[t.dup, t.clone].each do |c|
  puts "copy: " + stored(c.attributes)
  puts "new: " + [c.id == t.id, c.new_record?, c == t].inspect
  c.list.push("more")
  c.list[0] << "!"
  c.list[1] << 2
  c.list[2]["k"] << "!"
  c.extra[:a][:b] << "z"
  c.extra["n"] = 1
  c.name << "?"
end
puts "original: " + stored(t.attributes)
t = Tally.new(list: ["x"], extra: { k: "v" })
s = Sheet.new(state: "a")
[t.dup.list[0].equal?(t.list[0]), t.dup.extra[:k].equal?(t.extra[:k]), s.dup.state.equal?(s.state)].each { |same| puts "a String is shared: " + same.to_s }
puts "nil kept: " + Tally.new(list: nil).dup.has_attribute?("list").to_s
puts "times kept: " + stored(Parcel.new(created_at: Time.utc(2020), due: Time.utc(2021)).dup.attributes)

puts "== a Hash by Symbol"
h = TableCast.new(v: { a: { b: [{ c: 1 }] }, "k" => nil }).v
puts "read: " + [h[:a], h["a"], h[:a][:b], h[:a][:b][0][:c], h[:k], h[:none]].inspect
puts "asked: " + [h.key?(:a), h.has_key?("a"), h.include?(:k), h.member?(:none)].inspect
puts "dug: " + [h.dig(:a, :b, 0, :c), h.dig("a", "none"), h.fetch(:a, 0) == h["a"], h.fetch(:none, 0)].inspect
puts "not there: " + attempt { h.fetch(:none) }
h[:z] = 5
h["z"] = 6
h[:m] = { n: 1 }
puts "assigned: " + h.keys.inspect + " " + h["z"].inspect + " " + h[:m][:n].inspect
puts "deleted: " + h.delete(:z).inspect + " " + h.keys.inspect
puts "equal: " + [TableCast.new(v: { a: 1 }).v == { "a" => 1 }, TableCast.new(v: { a: 1 }).attributes["v"]["a"]].inspect
l = ListCast.new(v: [{ a: 1 }]).v
puts "in a list: " + [l[0][:a], l[0]["a"]].inspect
p1 = Parcel.new(extra: { a: 1 })
p1.extra[:b] = 2
puts "in place: " + stored(p1.attributes["extra"]) + " " + p1.extra[:b].inspect
puts "in the app: " + Parcels.extras(Parcel.new(extra: { a: { b: 1 } })).inspect
puts "attributes: " + [p1.attributes["extra"][:a], p1.attributes.key?("extra"), p1.attributes.key?("name")].inspect

puts "== defaults"
puts stored(Tally.new.attributes)
puts "given: " + stored(Tally.new(blank: "1.5", wrong: 2).attributes)
puts "utc: " + stored(Tally.new.attributes["soon"])

puts "== casts"
[Set[1, 2], Set.new, (1..3), { a: 1 }, "ab", [(1..3)], [(1...3)], [(1..)], [Set[1, Time.utc(2026, 1, 2)]], [Rational(1, 2)], [:sym],
 [Date.new(2026, 1, 2), DateTime.new(2026, 1, 2, 3, 0, 0, "+02:00"), Time.new(2026, 1, 2, 3, 0, 0, "+02:00"), [Time.new(2026, 1, 2, 3, 0, 0, "+02:00")]],
 [Date.new(2026, 1, 2)..Date.new(2026, 1, 3)], [BigDecimal("1.0"), { a: BigDecimal("2.0") }]].each_with_index do |v, i|
  puts "Array " + i.to_s + ": " + stored(ListCast.new(v: v).attributes["v"])
end
puts "Hash: " + stored(TableCast.new(v: { r: (1..3), s: Set[1], t: Time.new(2026, 1, 2, 3, 0, 0, "+02:00"), d: Date.new(2026, 1, 2), n: { u: DateTime.new(2026, 1, 2, 3, 0, 0, "+02:00") }, 5 => 6 }).attributes["v"])
[Rational(7, 2), Rational(-7, 2), "Infinity", "-Infinity", -1.0 / 0.0, :sym].each_with_index do |v, i|
  puts "numbers " + i.to_s + ": " + [attempt { WholeCast.new(v: v).v.inspect }, attempt { DecimalCast.new(v: v).v.inspect }, attempt { shown(ExactCast.new(v: v).v) }].join(" ")
end
[Time.new(2026, 12, 30, 1, 0, 0, "+02:00"), DateTime.new(2026, 12, 30, 1, 0, 0, "+02:00"), 1_798_596_030, 1.5, Date.new(2026, 12, 30), Rational(1, 2), true, :sym, {}, (1..2)].each_with_index do |v, i|
  puts "times " + i.to_s + ": " + times(v)
end
[["abc"], ["2026"], ["2026", "12"], ["2026-12-30"], [2026, "abc"], [2026, "dec", "5"], [2026.5], [], [2026, 1, 2, "3.5"], [2026, 1, 2, 3, 4, 5, 600_000], [2026, nil, 3], [2026, 2, 30], [2026, 0], [nil], [true]].each_with_index do |v, i|
  puts "parts " + i.to_s + ": " + times(v)
end

puts "== text of a time"
TEXTS = ["Monday", "1e400", "2026", "5", "1.50", "2026-12", "2026-12-30 25:00", "abc", "2026-13-01", "12/30/2026", "", " ", "today", "1e3", "60", "2026-W53",
         "2026-12-30", "2026-12-30 10:20", "2026-12-30 10:20 PM", "2026-12-30 10:20:30.25 pm", "2026-12-30 12:00 AM", "20261230T102030", "2026-02-30", "30.12.2026", "30/12/2026 10:20",
         "30 Dec 2026", "Dec 30 2026 10:20", "Wed, 30 Dec 2026 10:20:30 +0200", "2026-12-30 10:20 EST", "2026-12-30 10:20 pm PST", "2026-12-30T10:20:30+02:00", "2026-12-30T10:20:30.5Z",
         "2026-12-30 10:20 UTC", "2026-03-08 02:30", "2026-07-30 23:30", "2026-12-30T22:20:30Z", "2026-12-30T01:20:30+09:00"]
["UTC", "America/Chicago", "Asia/Tokyo"].each do |zone|
  ActiveSupport.use_zone(zone) do
    TEXTS.each { |v| puts zone + " " + v.inspect + ": " + times(v) }
  end
end

puts "== names"
x = Crate.new(w: 4)
puts "has: " + ["w", "weight", "_id", "id", "note", "price", "nope"].map { |n| x.has_attribute?(n) }.inspect + " " + x.has_attribute?(:w).to_s
x.price = nil
puts "has nil: " + x.has_attribute?("price").to_s
puts "names: " + Crate.new.attribute_names.inspect + " " + Parcel.attribute_names.inspect
x = Crate.new(extra: { a: { b: [{ c: 5 }] }, "n" => nil }, code: "q")
puts "dotted: " + ["extra.a", "extra.a.b.0.c", "extra.a.b.1", "extra.a.b.c", "extra.n.x", "extra.none", "code.x", "price.x", "none.x"].map { |n| x[n] }.inspect
x.assign_attributes(nil)
x.attributes = nil
puts "assigned nothing: " + x.code + " " + Crate.new(nil).has_attribute?("_id").to_s
x = Parcel.new
x["rate"] = "2.5"
puts "a first write by the alias: " + stored(x.attributes) + " " + x.rate.inspect
x.assign_attributes(extra: { a: 1 }, tons: 2, tags: ["b"])
puts "a Hash assigned: " + stored(x.attributes)
x.assign_attributes(rt: 1, at: "2026-12-30T10:20:30Z", due: "2026-12-30", day: "2026-12-30", amount: "1.5", ref: HEX, sealed: "1")
puts "read by name: " + ["rt", :rate, "at", "due", "day", "amount", "ref", "sealed", "extra", :tags].map { |n| shown(x[n]) }.join(" ")
x.created_at = Time.utc(2026, 1, 2, 3, 4, 5)
x.updated_at = "2026-01-02 03:04:05"
puts "timestamps: " + stored(x.attributes["created_at"]) + " " + shown(x.created_at) + " " + stored(x.attributes["updated_at"])
puts "asked: " + Parcels.predicates(x).inspect + " " + Parcels.predicates(Parcel.new(tons: 0, rate: 0, sealed: false, tags: [], extra: {}, name: "", amount: 0)).inspect
