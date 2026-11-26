# frozen_string_literal: true
require_relative "../test_helper"

# `Rails.application.message_verifier(name)` and the
# `ActiveSupport::MessageVerifier` it answers, against tokens Rails 8.1.4
# minted with `config.load_defaults 8.1` and `secret_key_base = "test-secret"`:
#
#   v = Rails.application.message_verifier("invitations")
#   v.generate({ "team_ids" => [3, 5], "inviter_id" => 7,
#                "note" => "FYI <b> & \"q\"\né" }, purpose: :invitation)
#   v.generate("plain <text>")
#   v.generate([1, nil, true], purpose: "x", expires_at: Time.utc(2100, 1, 2, 3, 4, 5))
#   v.generate(1, purpose: "x", expires_at: Time.utc(2001, 1, 2, 3, 4, 5))
#
# Ruby-family lanes only, like the cookie jar's verifier beside it.
class ActiveSupportMessageVerifierTest < Minitest::Test
  RAILS_INVITATION =
    "eyJfcmFpbHMiOnsiZGF0YSI6eyJ0ZWFtX2lkcyI6WzMsNV0sImludml0ZXJfaWQiOjcsIm5vdGUiOiJGWUkgXHUwMDNjYlx1MDAzZSBcdTAwMjYgXCJxXCJcbsOpIn0sInB1ciI6Imludml0YXRpb24ifX0=" \
    "--5c3f8358e0ce6eb4ee8fadb58d2acef3278cbf1a"
  RAILS_PLAIN = "InBsYWluIFx1MDAzY3RleHRcdTAwM2Ui--b99ae7d1590c6502502cef47854ba57fb5434b1b"
  RAILS_EXPIRES_2100 =
    "eyJfcmFpbHMiOnsiZGF0YSI6WzEsbnVsbCx0cnVlXSwiZXhwIjoiMjEwMC0wMS0wMlQwMzowNDowNS4wMDBaIiwicHVyIjoieCJ9fQ==" \
    "--ec2ae3605d0aa9ee3aaa60447505eed3a6768820"
  RAILS_EXPIRED_2001 =
    "eyJfcmFpbHMiOnsiZGF0YSI6MSwiZXhwIjoiMjAwMS0wMS0wMlQwMzowNDowNS4wMDBaIiwicHVyIjoieCJ9fQ==" \
    "--8718278b0604a9c61e9e3e4ee5151e9c492f8ffe"

  def setup
    Rails.secret_key_base = "test-secret"
    Rails::Application::MESSAGE_VERIFIERS.clear
  end

  def test_generate_is_the_token_rails_mints
    payload = { "team_ids" => [3, 5], "inviter_id" => 7, "note" => "FYI <b> & \"q\"\né" }
    verifier = Rails.application.message_verifier("invitations")
    assert_equal RAILS_INVITATION, verifier.generate(payload, purpose: :invitation)
    assert_equal RAILS_PLAIN, verifier.generate("plain <text>")
  end

  def test_verified_reads_rails_tokens
    verifier = Rails.application.message_verifier("invitations")
    payload = { "team_ids" => [3, 5], "inviter_id" => 7, "note" => "FYI <b> & \"q\"\né" }
    assert_equal payload, verifier.verified(RAILS_INVITATION, purpose: :invitation)
    assert_equal payload, verifier.verified(RAILS_INVITATION, purpose: "invitation")
    assert_equal "plain <text>", verifier.verified(RAILS_PLAIN)
    assert_equal [1, nil, true], verifier.verified(RAILS_EXPIRES_2100, purpose: "x")
  end

  def test_verified_answers_nil_for_every_rejection
    verifier = Rails.application.message_verifier("invitations")
    assert_nil verifier.verified(RAILS_INVITATION)
    assert_nil verifier.verified(RAILS_INVITATION, purpose: :other)
    assert_nil verifier.verified(RAILS_PLAIN, purpose: :invitation)
    assert_nil verifier.verified(RAILS_EXPIRED_2001, purpose: "x")
    assert_nil verifier.verified(RAILS_INVITATION + "x", purpose: :invitation)
    assert_nil verifier.verified("abc")
    assert_nil verifier.verified(nil)
    assert_nil Rails.application.message_verifier("other").verified(RAILS_PLAIN)
  end

  def test_verify_raises_with_rails_reasons
    verifier = Rails.application.message_verifier("invitations")
    [
      [RAILS_INVITATION, nil, "mismatched purpose"],
      [RAILS_PLAIN, :invitation, "missing metadata"],
      [RAILS_EXPIRED_2001, "x", "expired"],
      ["abc", nil, "mismatched digest"],
      [nil, nil, "invalid message string"],
    ].each do |token, purpose, reason|
      error = assert_raises(ActiveSupport::MessageVerifier::InvalidSignature) { verifier.verify(token, purpose: purpose) }
      assert_equal reason, error.message
    end
    assert_equal "plain <text>", verifier.verify(RAILS_PLAIN)
  end

  def test_one_verifier_per_name
    verifier = Rails.application.message_verifier("invitations")
    assert_same verifier, Rails.application.message_verifier("invitations")
    refute_same verifier, Rails.application.message_verifier("other")
  end
end
