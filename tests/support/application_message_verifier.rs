//! `Rails.application.message_verifier(name)`: a model signs a Hash that mixes
//! an Array, an Integer and an optional String, reads it back by purpose, and
//! rescues `InvalidSignature` from `verify`. The tokens are the bytes Rails
//! 8.1.4 mints under `load_defaults 8.1` with `secret_key_base = "test-secret"`.

pub const SOURCE: &str = r#"module Invitation
  def self.token(ids, inviter_id, note)
    payload = { "team_ids" => ids, "inviter_id" => inviter_id }
    payload["note"] = note if note
    verifier.generate(payload, purpose: :invitation)
  end

  def self.inviter(token, purpose)
    payload = verifier.verified(token, purpose: purpose)
    return -1 unless payload.is_a?(Hash)
    Integer(payload["inviter_id"], exception: false) || -2
  end

  def self.ids(token)
    payload = verifier.verified(token, purpose: :invitation)
    return "none" unless payload.is_a?(Hash) && payload["team_ids"].is_a?(Array)
    payload["team_ids"].map { |id| Integer(id, exception: false) }.join(",")
  end

  def self.note(token)
    payload = verifier.verified(token, purpose: :invitation)
    payload.is_a?(Hash) ? payload["note"].to_s : "none"
  end

  def self.checked(token, purpose)
    payload = verifier.verify(token, purpose: purpose)
    payload.is_a?(Hash) ? "valid" : "not a hash"
  rescue ActiveSupport::MessageVerifier::InvalidSignature => error
    error.message
  end

  def self.verifier
    Rails.application.message_verifier("invitations")
  end
end
"#;

// Rails 8.1.4: `Rails.application.message_verifier("invitations")
// .generate({ "team_ids" => [3, 5], "inviter_id" => 7, "note" =>
// "FYI <b> & \"q\"\né" }, purpose: :invitation)`, and the same without the note.
pub const ASSERTIONS: &str = r#"
Rails.secret_key_base = "test-secret"
with_note = "eyJfcmFpbHMiOnsiZGF0YSI6eyJ0ZWFtX2lkcyI6WzMsNV0sImludml0ZXJfaWQiOjcsIm5vdGUiOiJGWUkgXHUwMDNjYlx1MDAzZSBcdTAwMjYgXCJxXCJcbsOpIn0sInB1ciI6Imludml0YXRpb24ifX0=--5c3f8358e0ce6eb4ee8fadb58d2acef3278cbf1a"
without_note = "eyJfcmFpbHMiOnsiZGF0YSI6eyJ0ZWFtX2lkcyI6WzNdLCJpbnZpdGVyX2lkIjo3fSwicHVyIjoiaW52aXRhdGlvbiJ9fQ==--cfd4ba7997c8c4dd3ee59290c7547d29c00bd46d"
minted = Invitation.token([3, 5], 7, "FYI <b> & \"q\"\né")
raise "token differs from rails: #{minted}" unless minted == with_note
minted = Invitation.token([3], 7, nil)
raise "token without note differs from rails: #{minted}" unless minted == without_note
raise "inviter" unless Invitation.inviter(with_note, :invitation) == 7
raise "inviter by string purpose" unless Invitation.inviter(with_note, "invitation") == 7
raise "other purpose" unless Invitation.inviter(with_note, :other) == -1
raise "tampered" unless Invitation.inviter(with_note + "x", :invitation) == -1
raise "ids" unless Invitation.ids(with_note) == "3,5"
raise "note" unless Invitation.note(with_note) == "FYI <b> & \"q\"\né"
raise "no note" unless Invitation.note(without_note) == ""
raise "verify" unless Invitation.checked(without_note, :invitation) == "valid"
raise "verify purpose" unless Invitation.checked(without_note, :other) == "mismatched purpose"
raise "verify digest" unless Invitation.checked("abc", :invitation) == "mismatched digest"
puts "message_verifier passed"
"#;
