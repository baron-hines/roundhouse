json.extract! shipment, :id, :name, :cargo, :weight_tons, :hazardous, :rate, :created_at, :updated_at
json.url shipment_url(shipment, format: :json)
