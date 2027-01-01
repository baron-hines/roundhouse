require "test_helper"

class ShipmentTest < ActiveSupport::TestCase
  test "starts each test with no shipment" do
    assert_equal 0, Shipment.count
    assert_empty Shipment.all.to_a
  end

  test "creates a shipment and finds it by its id" do
    shipment = Shipment.create!(name: "Coal", cargo: "anthracite", weight_tons: 120, hazardous: false, rate: 1.5)
    assert shipment.persisted?

    found = Shipment.find(shipment.id)
    assert_equal shipment.id, found.id
    assert_equal "Coal", found.name
    assert_equal "anthracite", found.cargo
    assert_equal 120, found.weight_tons
    assert_equal false, found.hazardous
    assert_equal 1.5, found.rate
    assert_not_nil found.created_at
    assert_equal found.created_at, found.updated_at
  end

  test "finds a shipment by its id as text" do
    shipment = Shipment.create!(name: "Coal", cargo: "anthracite")
    assert_equal "Coal", Shipment.find(shipment.id.to_s).name
  end

  test "saves a new shipment" do
    shipment = Shipment.new(name: "Steel", cargo: "beams")
    assert shipment.new_record?
    assert shipment.save
    assert_not shipment.new_record?
    assert_equal 1, Shipment.count
  end

  test "does not save an invalid shipment" do
    shipment = Shipment.create(name: "Steel")
    assert shipment.new_record?
    assert_equal ["Cargo can't be blank"], shipment.errors.full_messages
    assert_not shipment.save
    assert_raises(Mongoid::Errors::Validations) { shipment.save! }
    assert_raises(Mongoid::Errors::Validations) { Shipment.create!(cargo: "beams") }
    assert_equal 0, Shipment.count
  end

  test "raises for an id that no shipment has" do
    assert_raises(Mongoid::Errors::DocumentNotFound) { Shipment.find("0123456789abcdef01234567") }
    assert_raises(Mongoid::Errors::DocumentNotFound) { Shipment.find("nope") }
  end

  test "updates a shipment" do
    shipment = Shipment.create!(name: "Coal", cargo: "anthracite", rate: 1.5)
    assert shipment.update(weight_tons: "80", rate: nil)
    assert_not shipment.update(name: "")
    assert_raises(Mongoid::Errors::Validations) { shipment.update!(cargo: "") }

    found = Shipment.find(shipment.id)
    assert_equal ["Coal", "anthracite", 80, nil], [found.name, found.cargo, found.weight_tons, found.rate]
    assert_equal "Coal", shipment.reload.name
    assert_not shipment.changed?
  end

  test "destroys and deletes a shipment" do
    destroyed = Shipment.create!(name: "Coal", cargo: "anthracite")
    deleted = Shipment.create!(name: "Steel", cargo: "beams")
    assert destroyed.destroy
    assert destroyed.destroyed?
    assert_not destroyed.persisted?
    assert_not destroyed.new_record?
    assert deleted.delete
    assert_equal 0, Shipment.count
    assert_raises(Mongoid::Errors::DocumentNotFound) { deleted.reload }
  end

  test "lists every shipment" do
    Shipment.create!(name: "Coal", cargo: "anthracite")
    Shipment.create!(name: "Steel", cargo: "beams")
    assert_equal 2, Shipment.count
    assert_equal ["Coal", "Steel"], Shipment.all.map(&:name).sort
  end
end
