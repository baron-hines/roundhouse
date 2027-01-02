# frozen_string_literal: true
# What a document answers on Ruby alone, over runtime/ruby/mongoid/document.rb: Spinel calls no
# method by a name it is given, and its `name_changed?` takes no bounds.
module MongoidDocument
  module OnRuby
    UNSET = ActiveRecord::Base::DIRTY_UNSET

    def attribute_changed?(name, from: UNSET, to: UNSET)
      super(name) && _within_bounds?(attribute_change(name), from, to)
    end

    def saved_change_to_attribute?(name, from: UNSET, to: UNSET)
      super(name) && _within_bounds?(saved_change_to_attribute(name), from, to)
    end

    def _within_bounds?(pair, from, to)
      (from.equal?(UNSET) || pair[0] == from) && (to.equal?(UNSET) || pair[1] == to)
    end

    # `methods:` of a document's JSON.
    def _json_methods(given)
      Array(given).select { |name| respond_to?(name) }.to_h { |name| [name.to_s, send(name)] }
    end
  end
end

ActiveRecord::Base.prepend(MongoidDocument::OnRuby)

# JRuby's DateTime#to_time reads a date before 1582-10-15, which is a Julian one, as if it were Gregorian.
module MongoidJulianDates
  def to_time = julian? ? gregorian.to_time : super
end

if RUBY_ENGINE == "jruby"
  require "date"
  DateTime.prepend(MongoidJulianDates)
end
