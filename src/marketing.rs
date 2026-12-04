//! Business rules for the first acquisition loop. This module never runs an
//! executor, publishes material, or guesses the result of an external action.
use crate::{handoffs, model::*};
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::Url;

#[derive(Debug)]
pub struct Applied {
    pub changed: bool,
    pub conflict: bool,
    pub message: &'static str,
}

fn one_of(value: &str, allowed: &[&str], field: &str) -> Result<()> {
    if !allowed.contains(&value) {
        return Err(BusinessError::Invalid(format!("Invalid {field}: {value}")));
    }
    Ok(())
}

fn validate_sources(sources: &[Source]) -> Result<()> {
    for source in sources {
        required(&source.title, "source title")?;
        required(&source.evidence, "source evidence")?;
        if !(source.url.starts_with("https://") || source.url.starts_with("http://")) {
            return Err(BusinessError::Invalid(
                "Sources require an http(s) URL".into(),
            ));
        }
    }
    Ok(())
}

fn validate_brief(brief: &Brief) -> Result<()> {
    for (field, value) in [
        ("product", &brief.product),
        ("objective", &brief.objective),
        ("constraints", &brief.constraints),
    ] {
        required(value, field)?;
    }
    for (field, value) in [
        ("customer", &brief.customer),
        ("capabilities", &brief.capabilities),
        ("time budget", &brief.time_budget),
        ("money budget", &brief.money_budget),
        ("channels", &brief.channels),
    ] {
        if !value.is_empty() {
            required(value, field)?;
        }
    }
    validate_sources(&brief.materials)
}

fn validate_proposal(proposal: &ProposalInput) -> Result<()> {
    for (field, value) in [
        ("audience", &proposal.audience),
        ("action", &proposal.action),
        ("deliverables", &proposal.expected_deliverables),
        ("window", &proposal.observation_window),
        ("success criteria", &proposal.success_criteria),
        ("failure criteria", &proposal.failure_criteria),
        ("inconclusive criteria", &proposal.inconclusive_criteria),
        ("limits", &proposal.resource_limits),
        ("authorization scope", &proposal.authorization_scope),
    ] {
        required(value, field)?;
    }
    Ok(())
}

pub fn validate_execution_ref(reference: &ExecutionRef) -> Result<()> {
    required(&reference.namespace, "Execution source namespace")?;
    required(&reference.session_id, "native session ID")?;
    required(&reference.source_revision, "reference provenance/revision")?;
    one_of(
        &reference.harness,
        &["codex", "claude", "copilot"],
        "harness",
    )?;
    if let Some(segment) = &reference.segment
        && segment.end_offset <= segment.start_offset
    {
        return Err(BusinessError::Invalid(
            "Segment end must be after its start byte offset".into(),
        ));
    }
    Ok(())
}

fn experiment_mut<'a>(workspace: &'a mut Workspace, id: &str) -> Result<&'a mut Experiment> {
    workspace
        .experiments
        .iter_mut()
        .find(|e| e.id == id)
        .ok_or_else(|| BusinessError::NotFound("Experiment not found".into()))
}
fn attempt_mut<'a>(workspace: &'a mut Workspace, id: &str) -> Result<&'a mut Attempt> {
    workspace
        .attempts
        .iter_mut()
        .find(|a| a.id == id)
        .ok_or_else(|| BusinessError::NotFound("Handoff attempt not found".into()))
}
pub fn authorized(experiment: &Experiment, version: u32) -> Result<()> {
    if experiment.proposals.last().map(|p| p.version) != Some(version) {
        return Err(BusinessError::Conflict(
            "This proposal changed; review its current version".into(),
        ));
    }
    if !experiment
        .decisions
        .iter()
        .rev()
        .find(|d| d.version == version)
        .is_some_and(|d| d.approved)
    {
        return Err(BusinessError::Conflict(
            "This proposal version has no current founder approval".into(),
        ));
    }
    Ok(())
}

fn authorized_draft_attempt(
    workspace: &Workspace,
    attempt_id: &str,
    version: u32,
    digest: &str,
) -> Result<usize> {
    let (index, attempt) = workspace
        .attempts
        .iter()
        .enumerate()
        .find(|(_, attempt)| attempt.id == attempt_id)
        .ok_or_else(|| BusinessError::NotFound("Publication attempt not found".into()))?;
    if attempt.kind != "publish_package"
        || attempt.proposal_version != Some(version)
        || attempt
            .publish_package
            .as_ref()
            .is_none_or(|package| package.digest != digest)
    {
        return Err(BusinessError::Conflict(
            "Attempt, proposal version, and package digest do not match".into(),
        ));
    }
    let package = attempt.publish_package.as_ref().expect("validated package");
    if !crate::publish::supports_supervised_draft(&package.platform) {
        return Err(BusinessError::Invalid(format!(
            "Platform {:?} does not support supervised drafts",
            package.platform
        )));
    }
    let experiment_id = attempt
        .experiment_id
        .as_deref()
        .ok_or_else(|| BusinessError::Invalid("Package attempt has no experiment".into()))?;
    let experiment = workspace
        .experiments
        .iter()
        .find(|experiment| experiment.id == experiment_id)
        .ok_or_else(|| BusinessError::NotFound("Experiment not found".into()))?;
    authorized(experiment, version)?;
    Ok(index)
}

pub(crate) fn ensure_draft_outcome_resolved(attempt: &Attempt) -> Result<()> {
    if attempt
        .supervised_draft_history
        .last()
        .is_some_and(|event| {
            event.state == SupervisedDraftState::Unknown && event.reconciliation_of.is_none()
        })
    {
        return Err(BusinessError::Conflict(
            "Reconcile the unknown draft outcome before retrying".into(),
        ));
    }
    Ok(())
}

fn ensure_unknown_draft_allowed(attempt: &Attempt, version: u32, digest: &str) -> Result<()> {
    match attempt.supervised_draft_history.last() {
        None => Ok(()),
        Some(event)
            if event.state == SupervisedDraftState::Unknown
                && event.reconciliation_of.is_some() =>
        {
            Ok(())
        }
        Some(event)
            if event.state == SupervisedDraftState::PreparedInEditor
                && event.proposal_version == version
                && event.package_digest == digest =>
        {
            Ok(())
        }
        Some(event) if event.state == SupervisedDraftState::Unknown => Err(
            BusinessError::Conflict("Reconcile the unknown draft outcome before retrying".into()),
        ),
        Some(event) if event.state == SupervisedDraftState::VerifiedDraft => Err(
            BusinessError::Conflict("The draft outcome is already verified".into()),
        ),
        Some(_) => Err(BusinessError::Conflict(
            "Record matching editor preparation before an unknown outcome".into(),
        )),
    }
}

fn append_draft_event(attempt: &mut Attempt, mut event: SupervisedDraftEvent) -> bool {
    if attempt
        .supervised_draft_history
        .last()
        .is_some_and(|existing| {
            let mut candidate = (*existing).clone();
            candidate.id.clear();
            candidate.recorded_at = 0;
            candidate == event
        })
    {
        return false;
    }
    event.id = next_id("draft-event", attempt.supervised_draft_history.len());
    event.recorded_at = now();
    attempt.supervised_draft_history.push(event);
    true
}

pub(crate) fn authorized_preparation<'a>(
    workspace: &'a Workspace,
    experiment_id: &str,
    version: u32,
) -> Result<&'a Experiment> {
    let experiment = workspace
        .experiments
        .iter()
        .find(|e| e.id == experiment_id)
        .ok_or_else(|| BusinessError::NotFound("Experiment not found".into()))?;
    authorized(experiment, version)?;
    ensure_preparation_effects_resolved(workspace, experiment_id)?;
    Ok(experiment)
}

pub(crate) fn ensure_preparation_effects_resolved(
    workspace: &Workspace,
    experiment_id: &str,
) -> Result<()> {
    if experiment_has_unresolved_effects(workspace, experiment_id) {
        return Err(BusinessError::Conflict(
            "Reconcile unknown external effects before preparing another attempt".into(),
        ));
    }
    Ok(())
}

fn unresolved_effects(attempt: &Attempt) -> bool {
    attempt.returns.iter().any(|r| {
        r.input.external_effects == "unknown"
            && !attempt
                .reconciliations
                .iter()
                .any(|c| c.return_id == r.input.return_id)
    })
}

fn experiment_has_unresolved_effects(workspace: &Workspace, experiment_id: &str) -> bool {
    let source_attempt = workspace
        .experiments
        .iter()
        .find(|e| e.id == experiment_id)
        .and_then(|e| e.opportunity_id.as_ref())
        .and_then(|id| workspace.opportunities.iter().find(|o| &o.id == id))
        .map(|o| o.attempt_id.as_str());
    workspace.attempts.iter().any(|a| {
        (a.experiment_id.as_deref() == Some(experiment_id) || source_attempt == Some(a.id.as_str()))
            && unresolved_effects(a)
    })
}

fn validate_return(input: &ReturnInput, attempt: &Attempt) -> Result<()> {
    required(&input.return_id, "return ID")?;
    required(&input.summary, "summary")?;
    one_of(
        &input.status,
        &["succeeded", "partial", "failed", "unknown"],
        "execution status",
    )?;
    one_of(
        &input.external_effects,
        &["none", "confirmed", "unknown"],
        "external effects",
    )?;
    for reference in &input.execution_refs {
        validate_execution_ref(reference)?;
    }
    for deliverable in &input.deliverables {
        required(&deliverable.title, "deliverable title")?;
        required(&deliverable.media_type, "media type")?;
        if !(deliverable.reference.starts_with("https://")
            || deliverable.reference.starts_with("http://")
            || (deliverable.reference.starts_with("files/")
                && deliverable.reference.len() == 70
                && deliverable.reference[6..]
                    .chars()
                    .all(|c| c.is_ascii_hexdigit())))
        {
            return Err(BusinessError::Invalid(
                "Deliverables require an http(s) reference or an uploaded files/<sha256> reference"
                    .into(),
            ));
        }
    }
    if attempt.kind != "research" && !input.opportunities.is_empty() {
        return Err(BusinessError::Invalid(
            "Only research attempts return opportunities".into(),
        ));
    }
    if input.opportunities.len() > 3 {
        return Err(BusinessError::Invalid(
            "Research may return zero to three opportunities".into(),
        ));
    }
    if attempt.kind == "research" && input.opportunities.is_empty() && input.status == "succeeded" {
        required(
            input.no_opportunity_reason.as_deref().unwrap_or(""),
            "reason for no actionable opportunity",
        )?;
    }
    for opportunity in &input.opportunities {
        for (field, value) in [
            ("opportunity title", &opportunity.title),
            ("customer relevance", &opportunity.customer_relevance),
            ("why now", &opportunity.why_now),
            ("counterevidence", &opportunity.counterevidence),
            ("unknowns", &opportunity.unknowns),
            ("validation action", &opportunity.validation_action),
        ] {
            required(value, field)?;
        }
        if opportunity.sources.is_empty() {
            return Err(BusinessError::Invalid(
                "An opportunity needs source evidence".into(),
            ));
        }
        validate_sources(&opportunity.sources)?;
        if let Some(draft) = &opportunity.experiment_draft {
            validate_proposal(draft)?;
        }
    }
    if let Some(suggestion) = &input.brief_suggestion {
        validate_brief(suggestion)?;
    }
    Ok(())
}

fn action_materials(
    workspace: &Workspace,
    experiment_id: &str,
    version: u32,
    self_prepared: bool,
) -> Result<()> {
    let attempts: Vec<_> = workspace
        .attempts
        .iter()
        .filter(|a| a.experiment_id.as_deref() == Some(experiment_id))
        .collect();
    if experiment_has_unresolved_effects(workspace, experiment_id) {
        return Err(BusinessError::Conflict(
            "Reconcile unknown effects before recording an external action".into(),
        ));
    }
    if !self_prepared
        && !attempts.iter().any(|a| {
            a.proposal_version == Some(version)
                && a.returns.iter().any(|r| {
                    a.reviews
                        .iter()
                        .rev()
                        .find(|v| v.return_id == r.input.return_id)
                        .is_some_and(|v| v.accepted)
                })
        })
    {
        return Err(BusinessError::Conflict(
            "Accept returned materials for this version or explicitly record self-preparation"
                .into(),
        ));
    }
    Ok(())
}

fn content_digest(payload: &Value) -> String {
    // serde_json's map order is canonical here; retain omitted optional fields.
    format!("{:x}", Sha256::digest(payload.to_string().as_bytes()))
}

fn checked_original_text(payload: &Value, original_text: Option<String>) -> Result<String> {
    let text = original_text.unwrap_or_else(|| payload.to_string());
    let original: Value = serde_json::from_str(&text)
        .map_err(|e| BusinessError::Invalid(format!("Invalid original return: {e}")))?;
    if &original != payload {
        return Err(BusinessError::Invalid(
            "Original text and return content differ".into(),
        ));
    }
    Ok(text)
}

fn import_return(
    workspace: &mut Workspace,
    normalized: Value,
    original: Value,
    original_text: Option<String>,
) -> Result<Applied> {
    let original_text = checked_original_text(&original, original_text)?;
    let input: ReturnInput = serde_json::from_value(normalized.clone())
        .map_err(|e| BusinessError::Invalid(format!("Invalid return: {e}")))?;
    let digest = content_digest(&normalized);
    let attempt = workspace
        .attempts
        .iter()
        .find(|a| a.id == input.attempt_id)
        .ok_or_else(|| BusinessError::NotFound("Return refers to an unknown attempt".into()))?;
    if let Some(existing) = attempt
        .returns
        .iter()
        .find(|r| r.input.return_id == input.return_id)
    {
        // API serialization can expand defaults or omit null optional fields.
        // Equivalent typed input leaves the original payload and digest intact.
        if existing.digest == digest || existing.input == input {
            return Ok(unchanged());
        }
        if workspace.return_conflicts.iter().any(|c| {
            c.attempt_id == input.attempt_id
                && c.return_id == input.return_id
                && c.incoming_digest == digest
        }) {
            return Ok(Applied {
                changed: false,
                conflict: true,
                message: "This conflicting return is already preserved",
            });
        }
        workspace.return_conflicts.push(ReturnConflict {
            attempt_id: input.attempt_id,
            return_id: input.return_id,
            existing_digest: existing.digest.clone(),
            incoming_digest: digest,
            original,
            original_text,
            recorded_at: now(),
        });
        return Ok(Applied {
            changed: true,
            conflict: true,
            message: "Conflicting return preserved; effective return unchanged",
        });
    }
    validate_return(&input, attempt)?;
    for evidence in &input.opportunities {
        workspace.opportunities.push(Opportunity {
            id: next_id("opportunity", workspace.opportunities.len()),
            attempt_id: input.attempt_id.clone(),
            return_id: input.return_id.clone(),
            evidence: evidence.clone(),
            disposition: "unreviewed".into(),
            decisions: vec![],
        });
    }
    let attempt = attempt_mut(workspace, &input.attempt_id)?;
    for reference in &input.execution_refs {
        if !attempt.execution_refs.contains(reference) {
            attempt.execution_refs.push(reference.clone());
        }
    }
    attempt.returns.push(Receipt {
        input,
        digest,
        original,
        original_text,
        imported_at: now(),
    });
    Ok(Applied {
        changed: true,
        conflict: false,
        message: "Saved",
    })
}

pub fn apply(workspace: &mut Workspace, command: Command) -> Result<Applied> {
    apply_with_owner_decisions(workspace, command, true)
}

pub(crate) fn apply_with_owner_decisions(
    workspace: &mut Workspace,
    command: Command,
    owner: bool,
) -> Result<Applied> {
    match command {
        Command::SaveSettings { mut settings } => {
            settings.brand_name = settings.brand_name.trim().to_owned();
            settings.site_url = settings.site_url.trim().to_owned();
            settings.voice_notes = settings.voice_notes.trim().to_owned();
            settings.schedule_notes = settings.schedule_notes.trim().to_owned();
            for (field, value, max) in [
                ("brand_name", settings.brand_name.as_str(), 120),
                ("site_url", settings.site_url.as_str(), 512),
                ("voice_notes", settings.voice_notes.as_str(), 4000),
                ("schedule_notes", settings.schedule_notes.as_str(), 2000),
            ] {
                if value.chars().count() > max {
                    return Err(BusinessError::Invalid(format!(
                        "{field} exceeds {max} characters"
                    )));
                }
            }
            if !settings.site_url.is_empty() {
                let valid_chars = !settings
                    .site_url
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control());
                let parsed = Url::parse(&settings.site_url).ok();
                if !valid_chars
                    || parsed
                        .as_ref()
                        .is_none_or(|url| url.scheme() != "https" || url.host_str().is_none())
                {
                    return Err(BusinessError::Invalid(
                        "site_url must be an absolute https:// URL without whitespace".into(),
                    ));
                }
            }
            let mut channels = Vec::new();
            for channel in settings.enabled_channels {
                let channel = channel.trim().to_owned();
                if channel.is_empty()
                    || !crate::campaigns_track::CHANNELS.contains(&channel.as_str())
                {
                    return Err(BusinessError::Invalid(format!(
                        "Unknown channel '{channel}'. Allowed channels: {}",
                        crate::campaigns_track::CHANNELS.join(", ")
                    )));
                }
                if !channels.contains(&channel) {
                    channels.push(channel);
                }
            }
            settings.enabled_channels = channels;
            if workspace.settings == settings {
                return Ok(unchanged());
            }
            workspace.settings = settings;
        }
        Command::SaveBrief { brief } => {
            validate_brief(&brief)?;
            if workspace.brief.as_ref() == Some(&brief) {
                return Ok(unchanged());
            }
            workspace.brief_history.push(brief.clone());
            workspace.brief = Some(brief);
        }
        Command::CreateResearch {
            context,
            objective,
            authorization_scope,
        } => {
            if workspace.brief.is_none() {
                return Err(BusinessError::Invalid("Save a business brief first".into()));
            }
            required(&objective, "research objective")?;
            required(&authorization_scope, "authorization scope")?;
            let attempt = handoffs::research(workspace, context, objective, authorization_scope);
            workspace.attempts.push(attempt);
        }
        Command::DecideOpportunity {
            opportunity_id,
            disposition,
            reason,
        } => {
            one_of(
                &disposition,
                &["choose", "research", "watch", "dismiss"],
                "opportunity decision",
            )?;
            required(&reason, "decision reason")?;
            let opportunity = workspace
                .opportunities
                .iter_mut()
                .find(|o| o.id == opportunity_id)
                .ok_or_else(|| BusinessError::NotFound("Opportunity not found".into()))?;
            opportunity.decisions.push(OpportunityDecision {
                disposition: disposition.clone(),
                reason,
                recorded_at: now(),
            });
            opportunity.disposition = disposition;
        }
        Command::CreateExperiment {
            opportunity_id,
            proposal,
        } => {
            if workspace.brief.is_none() {
                return Err(BusinessError::Invalid("Save a business brief first".into()));
            }
            validate_proposal(&proposal)?;
            if let Some(id) = &opportunity_id
                && !workspace
                    .opportunities
                    .iter()
                    .any(|o| &o.id == id && o.disposition == "choose")
            {
                return Err(BusinessError::Invalid(
                    "Choose this opportunity before proposing an experiment".into(),
                ));
            }
            workspace.experiments.push(Experiment {
                id: next_id("experiment", workspace.experiments.len()),
                opportunity_id,
                proposals: vec![Proposal {
                    version: 1,
                    content: proposal,
                    created_at: now(),
                }],
                decisions: vec![],
                actions: vec![],
                observations: vec![],
                next_steps: vec![],
            });
        }
        Command::CreateDraftExperiment {
            opportunity_id,
            proposal,
        } => {
            if workspace.brief.is_none() {
                return Err(BusinessError::Invalid("Save a business brief first".into()));
            }
            let opportunity = workspace
                .opportunities
                .iter()
                .find(|o| o.id == opportunity_id)
                .ok_or_else(|| BusinessError::NotFound("Opportunity not found".into()))?;
            if workspace
                .experiments
                .iter()
                .any(|e| e.opportunity_id.as_ref() == Some(&opportunity_id))
            {
                return Ok(unchanged());
            }
            let proposal = proposal
                .or_else(|| opportunity.evidence.experiment_draft.clone())
                .ok_or_else(|| {
                    BusinessError::Invalid(
                        "This opportunity has no experiment draft; supply an edited proposal"
                            .into(),
                    )
                })?;
            validate_proposal(&proposal)?;
            if owner {
                let opportunity = workspace
                    .opportunities
                    .iter_mut()
                    .find(|o| o.id == opportunity_id)
                    .expect("validated opportunity");
                opportunity.disposition = "choose".into();
                opportunity.decisions.push(OpportunityDecision {
                    disposition: "choose".into(),
                    reason: "Founder selected this opportunity and reviewed its experiment draft"
                        .into(),
                    recorded_at: now(),
                });
            }
            workspace.experiments.push(Experiment {
                id: next_id("experiment", workspace.experiments.len()),
                opportunity_id: Some(opportunity_id),
                proposals: vec![Proposal {
                    version: 1,
                    content: proposal,
                    created_at: now(),
                }],
                decisions: vec![],
                actions: vec![],
                observations: vec![],
                next_steps: vec![],
            });
        }
        Command::ReviseProposal {
            experiment_id,
            proposal,
        } => {
            validate_proposal(&proposal)?;
            let experiment = experiment_mut(workspace, &experiment_id)?;
            if experiment
                .proposals
                .last()
                .is_some_and(|p| p.content == proposal)
            {
                return Ok(unchanged());
            }
            experiment.proposals.push(Proposal {
                version: experiment.proposals.len() as u32 + 1,
                content: proposal,
                created_at: now(),
            });
        }
        Command::DecideProposal {
            experiment_id,
            version,
            approved,
            reason,
        } => {
            required(&reason, "decision reason")?;
            let experiment = experiment_mut(workspace, &experiment_id)?;
            if experiment.proposals.last().map(|p| p.version) != Some(version) {
                return Err(BusinessError::Conflict(
                    "Decisions must reference the current proposal version".into(),
                ));
            }
            experiment.decisions.push(Decision {
                version,
                approved,
                reason,
                recorded_at: now(),
            });
        }
        Command::PrepareHandoff {
            experiment_id,
            version,
            context,
        } => {
            let experiment = authorized_preparation(workspace, &experiment_id, version)?;
            let attempt = handoffs::preparation(workspace, experiment, context);
            workspace.attempts.push(attempt);
        }
        Command::AttachExecution {
            attempt_id,
            execution_ref,
        } => {
            validate_execution_ref(&execution_ref)?;
            let attempt = attempt_mut(workspace, &attempt_id)?;
            if attempt.execution_refs.contains(&execution_ref) {
                return Ok(unchanged());
            }
            attempt.execution_refs.push(execution_ref);
        }
        Command::ImportReturn {
            payload,
            original_text,
        } => {
            return import_return(workspace, payload.clone(), payload, original_text);
        }
        Command::ImportTaskReturn {
            attempt_id,
            payload,
            original_text,
        } => {
            // Check the original bytes before making any task-scoped changes.
            let original_text = checked_original_text(&payload, original_text)?;
            if !workspace.attempts.iter().any(|a| a.id == attempt_id) {
                return Err(BusinessError::NotFound(
                    "Selected handoff task not found".into(),
                ));
            }
            let mut normalized = payload.clone();
            let object = normalized
                .as_object_mut()
                .ok_or_else(|| BusinessError::Invalid("Return must be a JSON object".into()))?;
            match object.get("attempt_id") {
                Some(Value::String(id)) if id == &attempt_id => {}
                None => {
                    object.insert("attempt_id".into(), Value::String(attempt_id));
                }
                _ => {
                    return Err(BusinessError::Invalid(
                        "Return attempt_id does not match the selected task".into(),
                    ));
                }
            }
            let missing_return_id = match object.get("return_id") {
                None => true,
                Some(Value::String(id)) => id.trim().is_empty(),
                _ => {
                    return Err(BusinessError::Invalid(
                        "return_id must be text or omitted".into(),
                    ));
                }
            };
            if missing_return_id {
                object.remove("return_id");
                let identity = content_digest(&normalized);
                normalized.as_object_mut().expect("object").insert(
                    "return_id".into(),
                    Value::String(format!("return-{identity}")),
                );
            }
            return import_return(workspace, normalized, payload, Some(original_text));
        }
        Command::ReviewReturn {
            attempt_id,
            return_id,
            accepted,
            note,
        } => {
            required(&note, "review note")?;
            let attempt = attempt_mut(workspace, &attempt_id)?;
            let receipt = attempt
                .returns
                .iter()
                .find(|r| r.input.return_id == return_id)
                .ok_or_else(|| BusinessError::NotFound("Return not found".into()))?;
            if accepted && receipt.input.deliverables.is_empty() {
                return Err(BusinessError::Invalid(
                    "There are no deliverables to accept".into(),
                ));
            }
            attempt.reviews.push(Review {
                return_id,
                accepted,
                note,
                recorded_at: now(),
            });
        }
        Command::ReconcileEffects {
            attempt_id,
            return_id,
            external_effects,
            evidence,
        } => {
            required(&evidence, "reconciliation evidence")?;
            one_of(
                &external_effects,
                &["none", "confirmed"],
                "reconciled external effects",
            )?;
            let attempt = attempt_mut(workspace, &attempt_id)?;
            if !attempt
                .returns
                .iter()
                .any(|r| r.input.return_id == return_id && r.input.external_effects == "unknown")
            {
                return Err(BusinessError::Invalid(
                    "Only an unknown effect can be reconciled".into(),
                ));
            }
            attempt.reconciliations.push(Reconciliation {
                return_id,
                external_effects,
                evidence,
                recorded_at: now(),
            });
        }
        Command::PrepareDraft {
            attempt_id,
            version,
            package_digest,
            evidence_kind,
            overwrite_check,
            evidence,
        } => {
            required(&evidence, "editor preparation evidence")?;
            if overwrite_check == OverwriteCheck::PopulatedConflict {
                return Err(BusinessError::Conflict(
                    "Refusing to overwrite populated editor content with a different digest".into(),
                ));
            }
            if !crate::publish::is_digest(&package_digest) {
                return Err(BusinessError::Invalid(
                    "Package digest must be a lowercase SHA-256 hex string".into(),
                ));
            }
            let index = authorized_draft_attempt(workspace, &attempt_id, version, &package_digest)?;
            ensure_draft_outcome_resolved(&workspace.attempts[index])?;
            let attempt = &mut workspace.attempts[index];
            let latest = attempt.supervised_draft_history.last();
            if latest.is_some_and(|event| {
                event.state == SupervisedDraftState::VerifiedDraft
                    && event.proposal_version == version
                    && event.package_digest == package_digest
            }) {
                return Err(BusinessError::Conflict(
                    "The package already has a verified draft".into(),
                ));
            }
            let changed = append_draft_event(
                attempt,
                SupervisedDraftEvent {
                    id: String::new(),
                    state: SupervisedDraftState::PreparedInEditor,
                    recorded_at: 0,
                    proposal_version: version,
                    package_digest: package_digest.clone(),
                    draft_id: None,
                    draft_url: None,
                    evidence_kind,
                    overwrite_check: Some(overwrite_check),
                    note: Some(evidence),
                    readback_evidence: None,
                    reconciliation_of: None,
                },
            );
            if !changed {
                return Ok(unchanged());
            }
        }
        Command::VerifyDraft {
            attempt_id,
            version,
            package_digest,
            draft_id,
            draft_url,
            readback_digest,
            evidence_kind,
            note,
        } => {
            let note = note.filter(|note| !note.trim().is_empty());
            required(&draft_id, "remote draft ID")?;
            if !crate::publish::is_digest(&package_digest) {
                return Err(BusinessError::Invalid(
                    "Package digest must be a lowercase SHA-256 hex string".into(),
                ));
            }
            if readback_digest != package_digest {
                return Err(BusinessError::Conflict(
                    "Read-back digest does not match the prepared package".into(),
                ));
            }
            if let Some(url) = &draft_url
                && !crate::publish::https_url(url)
            {
                return Err(BusinessError::Invalid(
                    "Draft URL must be an absolute HTTPS URL".into(),
                ));
            }
            let index = authorized_draft_attempt(workspace, &attempt_id, version, &package_digest)?;
            ensure_draft_outcome_resolved(&workspace.attempts[index])?;
            let attempt = &mut workspace.attempts[index];
            if attempt
                .supervised_draft_history
                .last()
                .is_some_and(|event| {
                    event.state == SupervisedDraftState::VerifiedDraft
                        && event.proposal_version == version
                        && event.package_digest == package_digest
                        && event.draft_id.as_deref() == Some(draft_id.as_str())
                        && event.draft_url == draft_url
                        && event.readback_evidence.as_deref() == Some(readback_digest.as_str())
                        && event.evidence_kind == evidence_kind
                        && event.note == note
                })
            {
                return Ok(unchanged());
            }
            if !attempt
                .supervised_draft_history
                .last()
                .is_some_and(|event| {
                    event.state == SupervisedDraftState::PreparedInEditor
                        && event.proposal_version == version
                        && event.package_digest == package_digest
                })
            {
                return Err(BusinessError::Conflict(
                    "Record matching editor preparation before draft read-back".into(),
                ));
            }
            let changed = append_draft_event(
                attempt,
                SupervisedDraftEvent {
                    id: String::new(),
                    state: SupervisedDraftState::VerifiedDraft,
                    recorded_at: 0,
                    proposal_version: version,
                    package_digest,
                    draft_id: Some(draft_id),
                    draft_url,
                    evidence_kind,
                    overwrite_check: None,
                    note,
                    readback_evidence: Some(readback_digest),
                    reconciliation_of: None,
                },
            );
            if !changed {
                return Ok(unchanged());
            }
        }
        Command::UnknownDraft {
            attempt_id,
            version,
            package_digest,
            evidence_kind,
            reason,
        } => {
            required(&reason, "unknown outcome reason")?;
            if !crate::publish::is_digest(&package_digest) {
                return Err(BusinessError::Invalid(
                    "Package digest must be a lowercase SHA-256 hex string".into(),
                ));
            }
            let index = authorized_draft_attempt(workspace, &attempt_id, version, &package_digest)?;
            if workspace.attempts[index]
                .supervised_draft_history
                .last()
                .is_some_and(|event| {
                    event.state == SupervisedDraftState::Unknown
                        && event.proposal_version == version
                        && event.package_digest == package_digest
                        && event.note.as_deref() == Some(reason.as_str())
                        && event.evidence_kind == evidence_kind
                        && event.reconciliation_of.is_none()
                })
            {
                return Ok(unchanged());
            }
            let attempt = &mut workspace.attempts[index];
            ensure_unknown_draft_allowed(attempt, version, &package_digest)?;
            let changed = append_draft_event(
                attempt,
                SupervisedDraftEvent {
                    id: String::new(),
                    state: SupervisedDraftState::Unknown,
                    recorded_at: 0,
                    proposal_version: version,
                    package_digest,
                    draft_id: None,
                    draft_url: None,
                    evidence_kind,
                    overwrite_check: None,
                    note: Some(reason),
                    readback_evidence: None,
                    reconciliation_of: None,
                },
            );
            if !changed {
                return Ok(unchanged());
            }
        }
        Command::ReconcileDraft {
            attempt_id,
            note,
            readback_evidence,
            evidence_kind,
        } => {
            required(&note, "draft reconciliation note")?;
            required(&readback_evidence, "draft read-back evidence")?;
            let attempt = attempt_mut(workspace, &attempt_id)?;
            if attempt
                .supervised_draft_history
                .last()
                .is_some_and(|event| {
                    event.state == SupervisedDraftState::Unknown
                        && event.reconciliation_of.is_some()
                        && event.note.as_deref() == Some(note.as_str())
                        && event.readback_evidence.as_deref() == Some(readback_evidence.as_str())
                        && event.evidence_kind == evidence_kind
                })
            {
                return Ok(unchanged());
            }
            let unresolved = attempt
                .supervised_draft_history
                .last()
                .filter(|event| {
                    event.state == SupervisedDraftState::Unknown
                        && event.reconciliation_of.is_none()
                })
                .cloned()
                .ok_or_else(|| {
                    BusinessError::Conflict("There is no unresolved unknown draft outcome".into())
                })?;
            let changed = append_draft_event(
                attempt,
                SupervisedDraftEvent {
                    id: String::new(),
                    state: SupervisedDraftState::Unknown,
                    recorded_at: 0,
                    proposal_version: unresolved.proposal_version,
                    package_digest: unresolved.package_digest,
                    draft_id: unresolved.draft_id,
                    draft_url: unresolved.draft_url,
                    evidence_kind,
                    overwrite_check: None,
                    note: Some(note),
                    readback_evidence: Some(readback_evidence),
                    reconciliation_of: Some(unresolved.id),
                },
            );
            if !changed {
                return Ok(unchanged());
            }
        }
        Command::ReviewDraft {
            attempt_id,
            event_id,
            choice,
            note,
        } => {
            let (index, attempt) = workspace
                .attempts
                .iter()
                .enumerate()
                .find(|(_, attempt)| attempt.id == attempt_id && attempt.kind == "publish_package")
                .ok_or_else(|| BusinessError::NotFound("Publication attempt not found".into()))?;
            let readback = choice == DraftReviewChoice::RequestReadback;
            let event = attempt
                .supervised_draft_history
                .last()
                .filter(|event| {
                    event.id == event_id
                        && if readback {
                            event.state == SupervisedDraftState::Unknown
                                && event.reconciliation_of.is_none()
                        } else {
                            event.state == SupervisedDraftState::VerifiedDraft
                        }
                })
                .ok_or_else(|| BusinessError::Conflict("The draft evidence changed".into()))?;
            if !readback {
                authorized_draft_attempt(
                    workspace,
                    &attempt_id,
                    event.proposal_version,
                    &event.package_digest,
                )?;
                let package = attempt.publish_package.as_ref().expect("validated package");
                let superseded = workspace.attempts[index + 1..].iter().any(|later| {
                    later.experiment_id == attempt.experiment_id
                        && later.publish_package.as_ref().is_some_and(|candidate| {
                            candidate.content == package.content
                                && candidate.platform == package.platform
                        })
                });
                let published = workspace.experiments.iter().any(|experiment| {
                    experiment.actions.iter().any(|action| {
                        action.publish_attempt_id.as_deref() == Some(attempt_id.as_str())
                    })
                });
                if superseded || published {
                    return Err(BusinessError::Conflict(
                        "The reviewed package was superseded or already published".into(),
                    ));
                }
            }
            if workspace
                .draft_reviews
                .iter()
                .rev()
                .find(|review| review.attempt_id == attempt_id)
                .is_some_and(|review| {
                    review.event_id == event_id && review.choice == choice && review.note == note
                })
            {
                return Ok(unchanged());
            }
            workspace.draft_reviews.push(DraftReview {
                attempt_id,
                event_id,
                choice,
                note,
                recorded_at: now(),
            });
        }
        Command::RecordAction {
            experiment_id,
            version,
            reference,
            note,
            self_prepared,
        } => {
            required(&reference, "actual action reference")?;
            required(&note, "action evidence/note")?;
            let experiment = workspace
                .experiments
                .iter()
                .find(|e| e.id == experiment_id)
                .ok_or_else(|| BusinessError::NotFound("Experiment not found".into()))?;
            authorized(experiment, version)?;
            action_materials(workspace, &experiment_id, version, self_prepared)?;
            let experiment = experiment_mut(workspace, &experiment_id)?;
            experiment.actions.push(Action {
                id: next_id("action", experiment.actions.len()),
                version,
                reference,
                note,
                self_prepared,
                historical: false,
                completed_at: None,
                publish_attempt_id: None,
                recorded_at: now(),
            });
        }
        Command::RecordHistoricalAction {
            experiment_id,
            version,
            reference,
            note,
            self_prepared,
            completed_at,
        } => {
            required(&reference, "historical action reference")?;
            required(&note, "founder-supplied historical action evidence/note")?;
            let experiment = workspace
                .experiments
                .iter()
                .find(|e| e.id == experiment_id)
                .ok_or_else(|| BusinessError::NotFound("Experiment not found".into()))?;
            let index = experiment
                .proposals
                .iter()
                .position(|p| p.version == version)
                .ok_or_else(|| {
                    BusinessError::NotFound("Historical proposal version not found".into())
                })?;
            let next = experiment.proposals.get(index + 1).ok_or_else(|| {
                BusinessError::Conflict("Use RecordAction for the current proposal version".into())
            })?;
            if completed_at == 0 || completed_at > now() {
                return Err(BusinessError::Invalid(
                    "Completion time must be a nonzero past timestamp".into(),
                ));
            }
            if completed_at < experiment.proposals[index].created_at
                || completed_at > next.created_at
            {
                return Err(BusinessError::Conflict("Completion must fall within the original proposal's interval, up to its next revision".into()));
            }
            let decision = experiment
                .decisions
                .iter()
                .enumerate()
                .filter(|(_, d)| d.version == version && d.recorded_at <= completed_at)
                .max_by_key(|(index, d)| (d.recorded_at, *index));
            if !decision.is_some_and(|(_, d)| d.approved) {
                return Err(BusinessError::Conflict(
                    "The original proposal was not approved at completion time".into(),
                ));
            }
            action_materials(workspace, &experiment_id, version, self_prepared)?;
            let experiment = experiment_mut(workspace, &experiment_id)?;
            experiment.actions.push(Action {
                id: next_id("action", experiment.actions.len()),
                version,
                reference,
                note,
                self_prepared,
                historical: true,
                completed_at: Some(completed_at),
                publish_attempt_id: None,
                recorded_at: now(),
            });
        }
        Command::RecordObservation {
            experiment_id,
            action_id,
            outcome,
            evidence,
            comparison,
            learning,
        } => {
            one_of(
                &outcome,
                &["success", "failure", "inconclusive"],
                "business outcome",
            )?;
            required(&evidence, "real observation evidence")?;
            required(&comparison, "comparison with original criteria")?;
            required(&learning, "learning")?;
            let experiment = experiment_mut(workspace, &experiment_id)?;
            let action = experiment
                .actions
                .iter()
                .find(|a| a.id == action_id)
                .ok_or_else(|| BusinessError::NotFound("Record the actual action first".into()))?;
            experiment.observations.push(Observation {
                id: next_id("observation", experiment.observations.len()),
                action_id,
                version: action.version,
                outcome,
                evidence,
                comparison,
                learning,
                recorded_at: now(),
            });
        }
        Command::DecideNext {
            experiment_id,
            observation_id,
            choice,
            reason,
        } => {
            one_of(&choice, &["continue", "adjust", "stop"], "next step")?;
            required(&reason, "next-step reason")?;
            let experiment = experiment_mut(workspace, &experiment_id)?;
            if !experiment
                .observations
                .iter()
                .any(|o| o.id == observation_id)
            {
                return Err(BusinessError::NotFound("Observation not found".into()));
            }
            experiment.next_steps.push(NextStep {
                observation_id,
                choice,
                reason,
                recorded_at: now(),
            });
        }
        Command::AdoptLearning {
            experiment_id,
            observation_id,
        } => {
            if workspace
                .adopted_learning
                .iter()
                .any(|l| l.experiment_id == experiment_id && l.observation_id == observation_id)
            {
                return Ok(unchanged());
            }
            let observation = workspace
                .experiments
                .iter()
                .find(|e| e.id == experiment_id)
                .and_then(|e| e.observations.iter().find(|o| o.id == observation_id))
                .ok_or_else(|| BusinessError::NotFound("Observation not found".into()))?;
            workspace.adopted_learning.push(AdoptedLearning {
                experiment_id,
                observation_id,
                text: observation.learning.clone(),
                recorded_at: now(),
            });
        }
    }
    Ok(Applied {
        changed: true,
        conflict: false,
        message: "Saved",
    })
}

fn unchanged() -> Applied {
    Applied {
        changed: false,
        conflict: false,
        message: "Already recorded; no duplicate created",
    }
}

#[cfg(test)]
mod settings_tests {
    use super::*;

    #[test]
    fn settings_trim_validate_channels_and_noop() {
        let mut workspace = Workspace::empty("local");
        let mut settings = WorkspaceSettings {
            brand_name: "  Example  ".into(),
            site_url: " https://example.com ".into(),
            enabled_channels: vec![" bluesky ".into(), "x".into(), "bluesky".into()],
            voice_notes: " voice ".into(),
            schedule_notes: " schedule ".into(),
        };
        assert!(
            apply(
                &mut workspace,
                Command::SaveSettings {
                    settings: settings.clone()
                }
            )
            .unwrap()
            .changed
        );
        assert_eq!(workspace.settings.brand_name, "Example");
        assert_eq!(workspace.settings.site_url, "https://example.com");
        assert_eq!(
            workspace.settings.enabled_channels,
            vec!["bluesky".to_owned(), "x".to_owned()]
        );
        assert_eq!(workspace.settings.voice_notes, "voice");
        let unchanged = workspace.settings.clone();
        assert!(
            !apply(
                &mut workspace,
                Command::SaveSettings {
                    settings: unchanged
                }
            )
            .unwrap()
            .changed
        );
        settings.site_url = "http://example.com".into();
        assert!(apply(&mut workspace, Command::SaveSettings { settings }).is_err());
        for site_url in ["https://", "https://bad host", "javascript:alert(1)"] {
            assert!(
                apply(
                    &mut workspace,
                    Command::SaveSettings {
                        settings: WorkspaceSettings {
                            site_url: site_url.into(),
                            ..WorkspaceSettings::default()
                        }
                    }
                )
                .is_err()
            );
        }
        assert!(
            apply(
                &mut workspace,
                Command::SaveSettings {
                    settings: WorkspaceSettings {
                        enabled_channels: vec!["unknown".into()],
                        ..WorkspaceSettings::default()
                    }
                }
            )
            .unwrap_err()
            .to_string()
            .contains("Allowed channels")
        );
        for (brand_name, site_url, voice_notes, schedule_notes) in [
            ("a".repeat(121), String::new(), String::new(), String::new()),
            (
                String::new(),
                String::new(),
                "a".repeat(4001),
                String::new(),
            ),
            (
                String::new(),
                String::new(),
                String::new(),
                "a".repeat(2001),
            ),
            (
                String::new(),
                format!("https://example.com/{}", "a".repeat(512)),
                String::new(),
                String::new(),
            ),
        ] {
            assert!(
                apply(
                    &mut workspace,
                    Command::SaveSettings {
                        settings: WorkspaceSettings {
                            brand_name,
                            site_url,
                            voice_notes,
                            schedule_notes,
                            ..WorkspaceSettings::default()
                        }
                    }
                )
                .is_err()
            );
        }
    }

    #[test]
    fn workspace_settings_are_backward_compatible_and_omitted_when_default() {
        let value = serde_json::to_value(Workspace::empty("local")).unwrap();
        assert!(value.get("settings").is_none());
        let old = value;
        let decoded: Workspace = serde_json::from_value(old).unwrap();
        assert_eq!(decoded.settings, WorkspaceSettings::default());
    }
}
