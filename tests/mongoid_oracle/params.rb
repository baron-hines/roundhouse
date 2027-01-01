# What an id is in URLs, pages and JSON: an app's files, and its controller test. The same test passes with Rails 8.1.4
# and Mongoid 9.1.1 and in the emitted app. To run it with them, against a server:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/params.rb
#
# tests/mongoid_params_mongo_runtime.rs adds each section to fixtures/tiny-mongoid.
require "tmpdir"
require "fileutils"

Dir.mktmpdir do |dir|
  FileUtils.cp_r(File.join(__dir__, "../../fixtures/tiny-mongoid/."), dir)
  File.read(__FILE__).split("\n__END__\n").last.split(/^# == /).drop(1).each do |section|
    path, source = section.split("\n", 2)
    FileUtils.mkdir_p(File.dirname(File.join(dir, path)))
    File.write(File.join(dir, path), source)
  end
  File.write(File.join(dir, "config/environment.rb"), <<~RUBY)
    require "rails"
    require "action_controller/railtie"
    require "jbuilder"
    require "mongoid"
    class Oracle < Rails::Application
      config.root = File.expand_path("..", __dir__)
      config.load_defaults 8.1
      config.eager_load = false
      config.secret_key_base = "oracle"
      config.logger = Logger.new(nil)
      config.hosts.clear
      config.action_dispatch.show_exceptions = :rescuable
      config.action_controller.allow_forgery_protection = false
    end
    Oracle.initialize!
  RUBY
  database = "oracle_params_#{Process.pid}"
  uri = "#{ENV.fetch("MONGODB_URI")}/#{database}"
  passed = system({ "MONGODB_URI" => uri, "RAILS_ENV" => "test", "TZ" => "UTC" }, "ruby", "-Itest", "test/controllers/pages_controller_test.rb", chdir: dir)
  require "mongo"
  Mongo::Logger.logger.level = Logger::WARN
  Mongo::Client.new(uri).tap { |client| client.database.drop }.close
  exit passed
end

__END__
# == config/routes.rb
Rails.application.routes.draw do
  root "shipments#index"
  resources :shipments
  get "pages/fresh", to: "pages#fresh"
  get "pages/given", to: "pages#given"
  get "pages/gone/:id", to: "pages#gone"
  get "pages/bare/:id", to: "pages#bare"
  get "pages/json/:id", to: "pages#json"
  get "pages/cached", to: "pages#cached"
  get "pages/looked_for/:id", to: "pages#looked_for"
  get "pages/:id", to: "pages#show"
  get "lost/:id", to: "lost#show"
end
# == app/models/plain.rb
class Plain
  include Mongoid::Document
  field :name, type: String
  field :wt, as: :weight, type: Integer
end
# == app/controllers/lost_controller.rb
class LostController < ApplicationController
  rescue_from Mongoid::Errors::DocumentNotFound, with: :lost

  def show
    render plain: Shipment.find(params[:id]).name
  end

  private

  def lost
    render plain: "lost", status: :gone
  end
end
# == app/controllers/pages_controller.rb
class PagesController < ApplicationController
  def show
    @shipment = Shipment.find(params[:id])
    render :show
  end

  def fresh
    @shipment = Shipment.new(name: "Coal")
    render :show
  end

  def given
    @shipment = Shipment.new(name: "Coal")
    @shipment.id = "64b7f0c2a1d3e4f5a6b7c8d9"
    render :show
  end

  def gone
    @shipment = Shipment.find(params[:id])
    @shipment.destroy
    render :show
  end

  def bare
    @plain = Plain.find(params[:id])
  end

  def cached
    shipment = Shipment.create!(name: "Coal", cargo: "anthracite")
    unsaved = Shipment.new(name: "Coal")
    changed = Shipment.new(name: "Coal", updated_at: Time.utc(2026, 1, 2, 3, 4, 6))
    kept = shipment.cache_key == "shipments/" + shipment.id.to_s
    render plain: [kept, unsaved.cache_key, unsaved.cache_version.inspect, changed.cache_version, shipment.cache_version.to_s.length].join(" ")
  end

  def json
    plain = Plain.find(params[:id])
    case params[:of]
    when "only" then render json: plain.as_json(only: [:wt, :_id])
    when "one" then render json: plain.as_json(only: :name)
    when "except" then render json: plain.as_json(except: [:_id, :id])
    when "text" then render json: plain.to_json
    when "list" then render json: [plain]
    when "shipment" then render json: Shipment.new(name: "Coal", rate: 1.5)
    else render json: plain
    end
  end

  def looked_for
    @shipment = Shipment.find_by(id: params[:id])
    render :show
  end
end
# == app/views/pages/show.html.erb
<p id="to_param"><%= @shipment.to_param.inspect %></p>
<p id="to_key"><%= @shipment.to_key.nil? ? "none" : @shipment.to_key.map(&:to_s).join("/") %></p>
<p id="id"><%= @shipment.id %></p>
<p id="cache_key"><%= @shipment.cache_key %></p>
<p id="cache_version"><%= @shipment.cache_version.nil? ? "none" : "some" %></p>
<div class="dom" id="<%= dom_id(@shipment) %>"></div>
<div class="dom_edit" id="<%= dom_id(@shipment, :edit) %>"></div>
<%= form_with(model: @shipment) do |form| %>
  <%= form.text_field :name %>
  <%= form.submit %>
<% end %>
<%= link_to "Show", @shipment, class: "shown" %>
<%= button_to "Destroy", @shipment, method: :delete %>
# == app/views/pages/bare.html.erb
<p id="to_param"><%= @plain.to_param %></p>
<p id="cache_key"><%= @plain.cache_key %></p>
<p id="cache_version"><%= @plain.cache_version.nil? ? "none" : "some" %></p>
<div class="dom" id="<%= dom_id(@plain) %>"></div>
# == test/controllers/pages_controller_test.rb
require "test_helper"

class PagesControllerTest < ActionDispatch::IntegrationTest
  setup do
    @shipment = Shipment.create!(name: "Coal", cargo: "anthracite")
  end

  test "a saved document" do
    id = @shipment.id.to_s
    get "/pages/#{id}"
    assert_response :success
    assert_select "#to_param", text: "\"#{id}\""
    assert_select "#to_key", text: id
    assert_select "#id", text: id
    assert_select "#cache_key", text: "shipments/#{id}"
    assert_select "#cache_version", text: "some"
    assert_select "div.dom#shipment_#{id}"
    assert_select "div.dom_edit#edit_shipment_#{id}"
    assert_select "form[action='/shipments/#{id}'] input[name='_method'][value='patch']"
    assert_select "form[action='/shipments/#{id}'] input[type='submit'][value='Update Shipment']"
    assert_select "form.button_to[action='/shipments/#{id}'] input[name='_method'][value='delete']"
    assert_select "a.shown[href='/shipments/#{id}']"
  end

  test "a new document has an id and is not named by it" do
    get "/pages/fresh"
    assert_response :success
    assert_select "#to_param", text: "nil"
    assert_select "#to_key", text: "none"
    assert_select "#cache_key", text: "shipments/new"
    assert_select "#cache_version", text: "none"
    assert_select "div.dom#new_shipment"
    assert_select "div.dom_edit#edit_shipment"
    assert_select "form[action='/shipments'] input[type='submit'][value='Create Shipment']"
    assert_select "form.button_to[action='/shipments']"
    assert_select "a.shown[href='/shipments']"
  end

  test "nor by one it is given" do
    get "/pages/given"
    assert_response :success
    assert_select "#id", text: "64b7f0c2a1d3e4f5a6b7c8d9"
    assert_select "#to_param", text: "nil"
    assert_select "#to_key", text: "none"
    assert_select "#cache_key", text: "shipments/new"
    assert_select "div.dom#new_shipment"
    assert_select "form[action='/shipments'] input[type='submit'][value='Create Shipment']"
  end

  test "a destroyed document" do
    id = @shipment.id.to_s
    get "/pages/gone/#{id}"
    assert_response :success
    assert_select "#to_param", text: "nil"
    assert_select "#to_key", text: id
    assert_select "#cache_key", text: "shipments/#{id}"
    assert_select "div.dom#shipment_#{id}"
    assert_select "div.dom_edit#edit_shipment_#{id}"
    assert_select "form[action='/shipments'] input[type='submit'][value='Create Shipment']"
    assert_select "form.button_to[action='/shipments']"
    assert_select "a.shown[href='/shipments']"
  end

  test "a document without timestamps" do
    plain = Plain.create!(name: "a")
    get "/pages/bare/#{plain.id}"
    assert_response :success
    assert_select "#to_param", text: plain.id.to_s
    assert_select "#cache_key", text: "plains/#{plain.id}"
    assert_select "#cache_version", text: "none"
    assert_select "div.dom#plain_#{plain.id}"
  end

  test "the scaffold's pages by an id in upper case" do
    get "/shipments/#{@shipment.id.to_s.upcase}"
    assert_response :success
    assert_select "#shipment_#{@shipment.id}"
    get "/shipments/#{@shipment.id}/edit"
    assert_response :success
    assert_select "form[action='/shipments/#{@shipment.id}'] input[name='_method'][value='patch']"
  end

  test "an id that finds nothing" do
    before = Shipment.count
    ["nope", "1", "ffffffffffffffffffffffff", "64b7f0c2a1d3e4f5a6b7c8d", "64b7f0c2a1d3e4f5a6b7c8d9a"].each do |id|
      get "/shipments/#{id}"
      assert_response :not_found
      get "/shipments/#{id}/edit"
      assert_response :not_found
      patch "/shipments/#{id}", params: { shipment: { name: "Ore" } }
      assert_response :not_found
      delete "/shipments/#{id}"
      assert_response :not_found
      get "/pages/looked_for/#{id}"
      assert_response :not_found
    end
    assert_equal before, Shipment.count
  end

  test "found by a condition on its id" do
    get "/pages/looked_for/#{@shipment.id}"
    assert_response :success
    assert_select "#id", text: @shipment.id.to_s
  end

  test "JSON" do
    get "/shipments/#{@shipment.id}.json"
    assert_response :success
    assert_match "{\"id\":\"#{@shipment.id}\",\"name\":\"Coal\"", response.body
    assert_match "/shipments/#{@shipment.id}.json\"}", response.body
    post "/shipments.json", params: { shipment: { name: "Steel", cargo: "beams" } }
    assert_response :created
    created = Shipment.where(name: "Steel").last
    assert_match "{\"id\":\"#{created.id}\"", response.body
    assert_match "/shipments/#{created.id}", response.headers["Location"]
  end

  test "a document as the key of a cache" do
    get "/pages/cached"
    assert_equal "true shipments/new nil 20260102030406000000000 23", response.body
  end

  test "a document as JSON" do
    plain = Plain.create!(name: "a", weight: 2)
    id = plain.id.to_s
    whole = "{\"_id\":\"#{id}\",\"name\":\"a\",\"wt\":2}"
    get "/pages/json/#{id}"
    assert_equal whole, response.body
    get "/pages/json/#{id}", params: { of: "text" }
    assert_equal whole, response.body
    get "/pages/json/#{id}", params: { of: "list" }
    assert_equal "[#{whole}]", response.body
    get "/pages/json/#{id}", params: { of: "only" }
    assert_equal "{\"_id\":\"#{id}\",\"wt\":2}", response.body
    get "/pages/json/#{id}", params: { of: "one" }
    assert_equal "{\"name\":\"a\"}", response.body
    get "/pages/json/#{id}", params: { of: "except" }
    assert_equal "{\"name\":\"a\",\"wt\":2}", response.body
    get "/pages/json/#{id}", params: { of: "shipment" }
    assert_match(/\A{"_id":"[0-9a-f]{24}","cargo":null,"created_at":null,"hazardous":null,"name":"Coal","rate":1.5,"updated_at":null,"weight_tons":null}\z/, response.body)
  end

  test "changed by its id" do
    patch "/shipments/#{@shipment.id}", params: { shipment: { name: "Ore" } }
    assert_redirected_to "/shipments/#{@shipment.id}"
    assert_equal "Ore", @shipment.reload.name
    patch "/shipments/#{@shipment.id}", params: { shipment: { name: "" } }
    assert_response :unprocessable_content
    assert_select "form[action='/shipments/#{@shipment.id}'] input[name='_method'][value='patch']"
    delete "/shipments/#{@shipment.id}"
    assert_redirected_to "/shipments"
    get "/shipments/#{@shipment.id}"
    assert_response :not_found
  end

  test "a document not found, rescued by its error" do
    get "/lost/#{@shipment.id}"
    assert_equal "Coal", response.body
    get "/lost/ffffffffffffffffffffffff"
    assert_response :gone
    assert_equal "lost", response.body
  end

  test "its collection, emptied and dropped" do
    stored = Shipment.collection.find(_id: @shipment.id).first
    assert_equal ["_id", "name", "cargo", "updated_at", "created_at"], stored.keys
    assert_equal "anthracite", stored["cargo"]
    assert_kind_of Time, stored["created_at"]
    assert_equal 1, Shipment.collection.count_documents(_id: @shipment.id)
    Plain.create!(name: "a")
    assert Mongoid.truncate!
    assert_equal [0, 0], [Shipment.count, Plain.count]
    Shipment.create!(name: "Ore", cargo: "iron")
    assert Mongoid.purge!
    assert_equal 0, Shipment.count
  end
end
