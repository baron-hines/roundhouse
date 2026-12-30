Rails.application.routes.draw do
  root "shipments#index"
  resources :shipments
end
