require "test_helper"

class ShipmentsControllerTest < ActionDispatch::IntegrationTest
  setup do
    @shipment = Shipment.create!(name: "Coal", cargo: "anthracite", weight_tons: 120)
  end

  test "should get index" do
    get shipments_url
    assert_response :success
    assert_select "#shipments strong", text: "Name:", count: 1
    assert_match "anthracite", response.body
  end

  test "should get index as JSON" do
    get shipments_url(format: :json)
    assert_response :success
    assert_match "\"id\":\"#{@shipment.id}\"", response.body
  end

  test "should get new" do
    get new_shipment_url
    assert_response :success
  end

  test "should create shipment" do
    assert_difference("Shipment.count") do
      post shipments_url, params: { shipment: { name: "Steel", cargo: "beams", weight_tons: "80", hazardous: "1", rate: "2.5" } }
    end

    created = Shipment.all.find { |shipment| shipment.name == "Steel" }
    assert_redirected_to shipment_url(created)
    assert_equal 80, created.weight_tons
    assert_equal true, created.hazardous
    assert_equal 2.5, created.rate
  end

  test "should not create an invalid shipment" do
    assert_no_difference("Shipment.count") do
      post shipments_url, params: { shipment: { name: "", cargo: "beams" } }
    end

    assert_response :unprocessable_content
  end

  test "should show shipment" do
    get shipment_url(@shipment)
    assert_response :success
    assert_match "Coal", response.body
  end

  test "should get edit" do
    get edit_shipment_url(@shipment)
    assert_response :success
    assert_match "anthracite", response.body
  end

  test "should update shipment" do
    patch shipment_url(@shipment), params: { shipment: { name: "Coke", weight_tons: "90" } }
    assert_redirected_to shipment_url(@shipment)

    @shipment.reload
    assert_equal "Coke", @shipment.name
    assert_equal "anthracite", @shipment.cargo
    assert_equal 90, @shipment.weight_tons
  end

  test "should not update with an invalid shipment" do
    patch shipment_url(@shipment), params: { shipment: { name: "" } }
    assert_response :unprocessable_content
    assert_equal "Coal", @shipment.reload.name
  end

  test "should destroy shipment" do
    assert_difference("Shipment.count", -1) do
      delete shipment_url(@shipment)
    end

    assert_redirected_to shipments_url
  end

  test "should not find a missing shipment" do
    get shipment_url("0123456789abcdef01234567")
    assert_response :not_found
  end
end
