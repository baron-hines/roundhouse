class Shipment
  include Mongoid::Document
  include Mongoid::Timestamps
  field :name, type: String
  field :cargo, type: String
  field :weight_tons, type: Integer
  field :hazardous, type: Mongoid::Boolean
  field :rate, type: Float

  validates :name, :cargo, presence: true
end
