class Parcel
  include Mongoid::Document
  include Mongoid::Timestamps
  field :name, type: String
  field :due, type: Time
  field :at, type: DateTime
  field :day, type: Date
  field :amount, type: BigDecimal
  field :tons, type: Integer
  field :rt, as: :rate, type: Float
  field :sealed, type: Mongoid::Boolean
  field :tags, type: Array
  field :extra, type: Hash
  field :ref, type: BSON::ObjectId
  validates :name, :due, :at, :day, :amount, :tons, :rate, :sealed, :tags, :extra, :ref, presence: true
end

class Gauge
  include Mongoid::Document
  field :tons, type: Integer
  field :amount, type: BigDecimal
  field :rt, as: :rate, type: Float
  field :name, type: String
  field :due, type: Time
  field :limit, type: Integer, default: 7
  validates :tons, numericality: { only_integer: true, greater_than: 2 }, allow_nil: true
  validates :amount, numericality: { greater_than_or_equal_to: 2.5 }
  validates :rate, numericality: { less_than: 10 }, allow_blank: true
  validates :name, numericality: true, allow_nil: true
  validates :due, numericality: true, allow_nil: true
  validates :limit, numericality: { less_than: 10 }
end

class Sheet
  include Mongoid::Document
  field :name, type: String
  field :state, type: String
  field :level, type: Integer
  field :price, type: BigDecimal
  field :agreed, type: Mongoid::Boolean
  field :tags, type: Array
  field :extra, type: Hash
  field :closed, type: Time
  validates :name, length: { minimum: 2, maximum: 4 }, format: { with: /\A[a-z]+\z/ }, confirmation: true
  validates :state, inclusion: { in: %w[open shut] }, allow_nil: true
  validates :state, exclusion: { in: %w[shut] }
  validates :level, inclusion: { in: [1, 2] }, allow_nil: true
  validates :price, comparison: { greater_than: 2 }, allow_nil: true
  validates :agreed, acceptance: true
  validates :tags, length: { minimum: 1 }, allow_nil: true
  validates :extra, length: { maximum: 1 }, allow_nil: true
  validates :closed, absence: true
end

class Tally
  include Mongoid::Document
  field :blank, type: Float, default: -> { "" }
  field :text, type: Integer, default: -> { "4" }
  field :fixed, type: Integer, default: 7
  field :wrong, type: Integer, default: -> { "zz" }
  field :soon, type: Time, default: -> { DateTime.new(2026, 1, 2, 3, 4, 5, "+02:00") }
  field :name, type: String
  field :list, type: Array
  field :extra, type: Hash
  field :label, type: String, default: -> { name.to_s + "!" }

  def name=(value)
    super(value.to_s + ".")
  end

  # Changes what it is given: nothing of the original's, in a `dup`.
  def list=(value)
    value[1] << value[1].size if value.is_a?(Array) && value[1].is_a?(Array)
    super(value)
  end

  def extra=(value)
    if value.is_a?(Hash)
      value.each { |_key, inner| inner.each { |_name, list| list << "own" if list.is_a?(Array) } if inner.is_a?(Hash) }
    end
    super(value)
  end
end
