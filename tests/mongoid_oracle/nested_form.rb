# A form with the fields of embedded documents (`fields_for`): an app's files, and its controller test. The same test passes
# with Rails 8.1.4 and Mongoid 9.1.1 and in the emitted app. To run it with them, against a server:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/nested_form.rb
#
# tests/mongoid_nested_mongo_runtime.rs adds each section to fixtures/tiny-mongoid.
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
  database = "oracle_nested_#{Process.pid}"
  uri = "#{ENV.fetch("MONGODB_URI")}/#{database}"
  passed = system({ "MONGODB_URI" => uri, "RAILS_ENV" => "test", "TZ" => "UTC" }, "ruby", "-Itest", "test/controllers/crates_controller_test.rb", chdir: dir)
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
  get "crates/:id/given", to: "crates#given"
  get "named/:name", to: "crates#named"
  resources :crates
end
# == app/models/crate.rb
class Crate
  include Mongoid::Document
  include Mongoid::Timestamps
  field :name, type: String
  embeds_many :inspections
  embeds_one :label
  validates :name, presence: true
  accepts_nested_attributes_for :inspections, allow_destroy: true, reject_if: :all_blank
  accepts_nested_attributes_for :label
end
# == app/models/inspection.rb
class Inspection
  include Mongoid::Document
  field :inspector, type: String
  field :score, type: Integer
  embedded_in :crate
  validates :inspector, presence: true
end
# == app/models/label.rb
class Label
  include Mongoid::Document
  field :code, type: String
  embedded_in :crate
end
# == app/controllers/crates_controller.rb
class CratesController < ApplicationController
  before_action :set_crate, only: %i[ show edit update destroy given ]

  def index
    @crates = Crate.all
  end

  def show
  end

  def new
    @crate = Crate.new
    @crate.inspections.build
    @crate.build_label
  end

  def edit
  end

  def given
  end

  def named
    one = Crate.find_by(name: params[:name])
    redirect_to crate_url(one)
  end

  def create
    @crate = Crate.new(crate_params)

    respond_to do |format|
      if @crate.save
        format.html { redirect_to @crate, notice: "Crate was successfully created." }
      else
        format.html { render :new, status: :unprocessable_content }
      end
    end
  end

  def update
    respond_to do |format|
      if @crate.update(crate_params)
        format.html { redirect_to @crate, notice: "Crate was successfully updated.", status: :see_other }
      else
        format.html { render :edit, status: :unprocessable_content }
      end
    end
  end

  def destroy
    @crate.destroy!
    redirect_to crates_path, status: :see_other
  end

  private
    def set_crate
      @crate = Crate.find(params.expect(:id))
    end

    def crate_params
      params.expect(crate: [ :name, inspections_attributes: [[ :id, :inspector, :score, :_destroy ]], label_attributes: [ :id, :code ] ])
    end
end
# == app/views/crates/_form.html.erb
<%= form_with(model: crate) do |form| %>
  <% crate.errors.each do |error| %>
    <p class="error"><%= error.full_message %></p>
  <% end %>
  <%= form.text_field :name %>
  <%= form.fields_for :inspections do |inspection| %>
    <div class="inspection">
      <%= inspection.label :inspector %>
      <%= inspection.text_field :inspector %>
      <%= inspection.number_field :score %>
      <%= inspection.checkbox :_destroy %>
    </div>
  <% end %>
  <%= form.fields_for :label do |label| %>
    <%= label.text_field :code %>
  <% end %>
  <%= form.submit %>
<% end %>
# == app/views/crates/new.html.erb
<%= render "form", crate: @crate %>
# == app/views/crates/edit.html.erb
<%= render "form", crate: @crate %>
# == app/views/crates/given.html.erb
<%= form_with(model: @crate) do |form| %>
  <%= form.fields_for :inspections, @crate.inspections do |inspection| %>
    <%= inspection.text_field :inspector, class: "listed" %>
  <% end %>
  <%= form.fields_for :inspections, @crate.inspections.last do |inspection| %>
    <%= inspection.text_field :inspector, class: "one" %>
  <% end %>
<% end %>
# == app/views/crates/index.html.erb
<% @crates.each do |crate| %>
  <p class="crate"><%= crate.name %></p>
<% end %>
# == app/views/crates/show.html.erb
<h1><%= @crate.name %></h1>
<ul>
  <% @crate.inspections.each do |inspection| %>
    <li><%= inspection.inspector %> <%= inspection.score %></li>
  <% end %>
</ul>
<p id="label"><%= @crate.label&.code %></p>
# == test/controllers/crates_controller_test.rb
require "test_helper"

class CratesControllerTest < ActionDispatch::IntegrationTest
  setup do
    @crate = Crate.new(name: "pine")
    @crate.inspections.build(inspector: "ann", score: 3)
    @crate.inspections.build(inspector: "bob", score: 4)
    @crate.build_label(code: "c")
    @crate.save!
  end

  def inspectors(crate)
    crate.inspections.map { |inspection| "#{inspection.inspector} #{inspection.score}" }.join(", ")
  end

  test "a new one's form" do
    get new_crate_url
    assert_response :success
    assert_select "div.inspection", count: 1
    assert_select "label[for='crate_inspections_attributes_0_inspector']", text: "Inspector"
    assert_select "input#crate_inspections_attributes_0_inspector[name='crate[inspections_attributes][0][inspector]']", count: 1
    assert_select "input[type='checkbox'][name='crate[inspections_attributes][0][_destroy]'][value='1']", count: 1
    assert_select "input[name='crate[inspections_attributes][0][id]']", count: 0
    assert_select "input#crate_label_attributes_code[name='crate[label_attributes][code]']", count: 1
    assert_select "input[name='crate[label_attributes][id]']", count: 0
  end

  test "a stored one's form" do
    get edit_crate_url(@crate)
    assert_response :success
    assert_select "div.inspection", count: 2
    assert_select "input[name='crate[inspections_attributes][0][inspector]'][value='ann']", count: 1
    assert_select "input[name='crate[inspections_attributes][1][score]'][value='4']", count: 1
    assert_select "input[type='hidden'][name='crate[inspections_attributes][0][id]'][value='#{@crate.inspections.first.id}']", count: 1
    assert_select "input[type='hidden'][name='crate[inspections_attributes][1][id]'][value='#{@crate.inspections.last.id}']", count: 1
    assert_select "input[type='checkbox'][checked]", count: 0
    assert_select "input[name='crate[label_attributes][code]'][value='c']", count: 1
    assert_select "input[type='hidden'][name='crate[label_attributes][id]'][value='#{@crate.label.id}']", count: 1
  end

  test "the fields of those it is given" do
    get "/crates/#{@crate.id}/given"
    assert_response :success
    assert_select "input.listed", count: 2
    assert_select "input.listed[name='crate[inspections_attributes][1][inspector]'][value='bob']", count: 1
    assert_select "input.one[name='crate[inspections_attributes][2][inspector]'][value='bob']", count: 1
  end

  test "one found by its name is redirected to" do
    @crate.update!(name: "ash")
    get "/named/ash"
    assert_redirected_to crate_url(@crate)
  end

  test "creates them" do
    assert_difference("Crate.count") do
      post crates_url, params: { crate: { name: "oak", inspections_attributes: { "0" => { inspector: "cat", score: "5", _destroy: "0" }, "1" => { inspector: "", score: "", _destroy: "0" } }, label_attributes: { code: "d" } } }
    end
    created = Crate.find_by(name: "oak")
    assert_redirected_to crate_url(created)
    assert_equal "cat 5", inspectors(created)
    assert_equal "d", created.label.code
  end

  test "changes, removes and adds them" do
    ann = @crate.inspections.first.id.to_s
    bob = @crate.inspections.last.id.to_s
    patch crate_url(@crate), params: { crate: { name: "elm", inspections_attributes: { "0" => { id: ann, inspector: "ann", score: "9", _destroy: "0" }, "1" => { id: bob, inspector: "bob", score: "4", _destroy: "1" }, "2" => { inspector: "cat", score: "5", _destroy: "0" } }, label_attributes: { id: @crate.label.id.to_s, code: "e" } } }
    assert_redirected_to crate_url(@crate)
    follow_redirect!
    assert_select "h1", text: "elm"
    assert_select "li", count: 2
    assert_select "#label", text: "e"
    stored = Crate.find(@crate.id)
    assert_equal "ann 9, cat 5", inspectors(stored)
    assert_equal ann, stored.inspections.first.id.to_s
  end

  test "one that is not valid is shown again" do
    ann = @crate.inspections.first.id.to_s
    bob = @crate.inspections.last.id.to_s
    patch crate_url(@crate), params: { crate: { name: "elm", inspections_attributes: { "0" => { id: ann, inspector: "", score: "9" }, "1" => { id: bob, _destroy: "1" } } } }
    assert_response :unprocessable_content
    assert_select "p.error", text: "Inspections is invalid"
    assert_select "input[name='crate[inspections_attributes][0][score]'][value='9']", count: 1
    assert_select "input[type='hidden'][name='crate[inspections_attributes][0][id]'][value='#{ann}']", count: 1
    assert_select "input[type='checkbox'][name='crate[inspections_attributes][0][_destroy]'][checked]", count: 0
    assert_select "input[type='checkbox'][name='crate[inspections_attributes][1][_destroy]'][checked]", count: 1
    assert_equal "ann 3, bob 4", inspectors(Crate.find(@crate.id))
  end

  test "another's id is not found" do
    patch crate_url(@crate), params: { crate: { name: "elm", inspections_attributes: { "0" => { id: "5f000000000000000000abcd", inspector: "dot" } } } }
    assert_response :not_found
    assert_equal "pine", Crate.find(@crate.id).name
  end

  test "a list of them, as JSON sends it" do
    patch crate_url(@crate), params: { crate: { inspections_attributes: [{ inspector: "dot", score: 1 }] } }, as: :json
    assert_equal "ann 3, bob 4, dot 1", inspectors(Crate.find(@crate.id))
  end
end
