//! Email notices for debater profile claims, sent with the account mail sender.

use sqlx::AnyPool;

use crate::{ApiError, AppState, account::mail};

pub(super) const REVIEW_PATH: &str = "/core/claim-debater/review/";
const PROFILE_PATH: &str = "/core/my-profile/";

pub(super) struct Submission {
    pub(super) claimant: String,
    pub(super) username: String,
    pub(super) debater: String,
    pub(super) school: String,
}

pub(super) struct Decision {
    pub(super) email: String,
    pub(super) debater: String,
    pub(super) approved: bool,
    pub(super) reason: String,
}

/// Active superusers with an address. Only superusers can open the review queue.
async fn reviewers(pool: &AnyPool) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar::<_, String>(
        "SELECT TRIM(COALESCE(email,'')) FROM core_user
         WHERE is_active AND is_superuser AND TRIM(COALESCE(email,''))<>'' ORDER BY id",
    )
    .fetch_all(pool)
    .await
}

pub(super) fn submitted_body(site: &str, origin: &str, claim: &Submission) -> String {
    let who = if claim.claimant.is_empty() || claim.claimant == claim.username {
        claim.username.clone()
    } else {
        format!("{} ({})", claim.claimant, claim.username)
    };
    format!(
        "Hello from {site}!\n\n{who} has asked to claim the debater profile {} ({}).\n\nThe request waits in the claim review queue until a site administrator approves or denies it:\n{origin}{REVIEW_PATH}\n\nThank you for using {site}!\n",
        claim.debater, claim.school
    )
}

pub(super) fn decided_body(site: &str, origin: &str, decision: &Decision) -> String {
    let outcome = if decision.approved {
        format!(
            "Your request to claim the debater profile {} was approved. The profile is now linked to your account, and you can edit it from {origin}{PROFILE_PATH}",
            decision.debater
        )
    } else {
        let reason = decision.reason.trim();
        let reason = if reason.is_empty() {
            String::new()
        } else {
            format!("\n\nReason given: {reason}")
        };
        format!(
            "Your request to claim the debater profile {} was not approved.{reason}\n\nYou can see your claim requests at {origin}{PROFILE_PATH}",
            decision.debater
        )
    };
    format!("Hello from {site}!\n\n{outcome}\n\nThank you for using {site}!\n")
}

/// Tells every reviewer about a new claim without delaying the claimant's response.
pub(super) fn submitted(state: &AppState, origin: &str, claim: Submission) {
    let state = state.clone();
    let origin = origin.to_owned();
    tokio::spawn(async move {
        let result = async {
            let site = mail::site(&state).await?;
            let body = submitted_body(&site, &origin, &claim);
            for to in reviewers(&state.pool).await? {
                if let Err(error) =
                    mail::send(&to, &site, "Debater profile claim to review", body.clone()).await
                {
                    eprintln!("Claim review notice to a reviewer failed: {error:?}");
                }
            }
            Ok::<(), ApiError>(())
        }
        .await;
        if let Err(error) = result {
            eprintln!("Claim review notice failed: {error:?}");
        }
    });
}

/// Tells the claimant whether their claim was approved or denied.
pub(super) fn decided(state: &AppState, origin: &str, decision: Decision) {
    if decision.email.trim().is_empty() {
        return;
    }
    let state = state.clone();
    let origin = origin.to_owned();
    tokio::spawn(async move {
        let result = async {
            let site = mail::site(&state).await?;
            let subject = if decision.approved {
                "Your debater profile claim was approved"
            } else {
                "Your debater profile claim was not approved"
            };
            let body = decided_body(&site, &origin, &decision);
            mail::send(decision.email.trim(), &site, subject, body).await
        }
        .await;
        if let Err(error) = result {
            eprintln!("Claim decision notice failed: {error:?}");
        }
    });
}

#[cfg(test)]
mod tests;
