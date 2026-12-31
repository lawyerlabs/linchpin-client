//! Private product-to-Auth plan checks (ADR 0013).
use crate::{Secret, Server, Trust, transport::Transport};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

const BUDGET: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
pub enum PlanProduct {
    Sign,
    Share,
}
impl PlanProduct {
    pub fn audience(self) -> &'static str {
        match self {
            Self::Sign => "linchpin:sign:management",
            Self::Share => "linchpin:share:management",
        }
    }
    fn operation(self, activation: bool) -> &'static str {
        match (self, activation) {
            (Self::Sign, false) => "sign.plan.read",
            (Self::Share, false) => "share.plan.read",
            (Self::Sign, true) => "sign.plan.activate",
            (Self::Share, true) => "share.plan.activate",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Admission,
    Effect,
    Disclosure,
}

/// Sign staff operations admitted for the browser PWA.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignOperation {
    SubmissionSend,
    SubmissionRead,
    DraftCreate,
    DraftSave,
    DraftRead,
    DraftList,
    DraftDelete,
    RecordList,
    RecordRead,
    RecordDelete,
}

impl SignOperation {
    fn wire(self) -> &'static str {
        match self {
            Self::SubmissionSend => "sign.submission.send",
            Self::SubmissionRead => "sign.submission.read",
            Self::DraftCreate => "sign.draft.create",
            Self::DraftSave => "sign.draft.save",
            Self::DraftRead => "sign.draft.read",
            Self::DraftList => "sign.draft.list",
            Self::DraftDelete => "sign.draft.delete",
            Self::RecordList => "sign.record.list",
            Self::RecordRead => "sign.record.read",
            Self::RecordDelete => "sign.record.delete",
        }
    }

    fn target_kind(self) -> &'static str {
        match self {
            Self::SubmissionSend | Self::SubmissionRead => "sign_submission",
            Self::DraftList | Self::RecordList => "sign_installation",
            Self::RecordRead | Self::RecordDelete => "sign_record",
            Self::DraftCreate | Self::DraftSave | Self::DraftRead | Self::DraftDelete => "sign_draft",
        }
    }

    fn submission(self) -> bool {
        matches!(self, Self::SubmissionSend | Self::SubmissionRead)
    }
    fn create(self) -> bool {
        matches!(self, Self::DraftCreate)
    }
    fn list(self) -> bool {
        matches!(self, Self::DraftList | Self::RecordList)
    }
}

impl StaffOp for SignOperation {
    fn wire_op(self) -> &'static str {
        self.wire()
    }
    fn kind(self) -> &'static str {
        self.target_kind()
    }
    fn is_list(self) -> bool {
        self.list()
    }
    fn is_create(self) -> bool {
        self.create()
    }
    fn is_submission(self) -> bool {
        self.submission()
    }
}

/// Draft staff operations admitted for the browser PWA.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftOperation {
    DocumentCreate,
    DocumentSave,
    DocumentRead,
    DocumentList,
    DocumentExport,
    DocumentDelete,
    DocumentRecover,
    ProceedingCreate,
    ProceedingSave,
    ProceedingRead,
    ProceedingList,
    ProceedingDelete,
    TemplateList,
    TemplateRead,
    TemplateCreate,
    TemplatePublish,
    TemplateSave,
    TemplateDelete,
}
impl DraftOperation {
    fn wire(self) -> &'static str {
        match self {
            Self::DocumentCreate => "draft.document.create",
            Self::DocumentSave => "draft.document.save",
            Self::DocumentRead => "draft.document.read",
            Self::DocumentList => "draft.document.list",
            Self::DocumentExport => "draft.document.export",
            Self::DocumentDelete => "draft.document.delete",
            Self::DocumentRecover => "draft.document.recover",
            Self::ProceedingCreate => "draft.proceeding.create",
            Self::ProceedingSave => "draft.proceeding.save",
            Self::ProceedingRead => "draft.proceeding.read",
            Self::ProceedingList => "draft.proceeding.list",
            Self::ProceedingDelete => "draft.proceeding.delete",
            Self::TemplateList => "draft.template.list",
            Self::TemplateRead => "draft.template.read",
            Self::TemplateCreate => "draft.template.create",
            Self::TemplatePublish => "draft.template.publish",
            Self::TemplateSave => "draft.template.save",
            Self::TemplateDelete => "draft.template.delete",
        }
    }
    fn target_kind(self) -> &'static str {
        match self {
            Self::DocumentList | Self::ProceedingList | Self::TemplateList => "draft_installation",
            Self::TemplateRead | Self::TemplateCreate | Self::TemplatePublish | Self::TemplateSave | Self::TemplateDelete => "draft_template",
            Self::ProceedingCreate | Self::ProceedingSave | Self::ProceedingRead | Self::ProceedingDelete => "draft_proceeding",
            _ => "draft_document",
        }
    }
    fn create(self) -> bool {
        matches!(self, Self::DocumentCreate | Self::ProceedingCreate)
    }
    fn list(self) -> bool {
        matches!(self, Self::DocumentList | Self::ProceedingList | Self::TemplateList)
    }
}
impl StaffOp for DraftOperation {
    fn wire_op(self) -> &'static str {
        self.wire()
    }
    fn kind(self) -> &'static str {
        self.target_kind()
    }
    fn is_list(self) -> bool {
        self.list()
    }
    fn is_create(self) -> bool {
        self.create()
    }
    fn is_submission(self) -> bool {
        false
    }
}

trait StaffOp: Copy {
    fn wire_op(self) -> &'static str;
    fn kind(self) -> &'static str;
    fn is_list(self) -> bool;
    fn is_create(self) -> bool;
    fn is_submission(self) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionError {
    Denied,
    Unavailable,
}

pub struct PlanGrant {
    pub deadline: Instant,
    user_id: String,
    device_id: String,
}

/// A validated staff admission decision. Callers compare grants across phases.
pub struct OwnedGrant {
    pub deadline: Instant,
    pub user_id: String,
    pub device_id: String,
    /// Present only when an operation used a member/Draft link.
    pub owner_user_id: Option<String>,
    requested_owner: Option<String>,
}
pub type SignGrant = OwnedGrant;
pub type DraftGrant = OwnedGrant;
impl OwnedGrant {
    /// `requested_owner` is the owner named in the check: `None` only for an
    /// ownerless create Admission.
    pub fn new(deadline: Instant, user_id: String, device_id: String, owner_user_id: Option<String>, requested_owner: Option<String>) -> Self {
        Self { deadline, user_id, device_id, owner_user_id, requested_owner }
    }
    /// Strict comparison: user, device and owner must all match. Sign relies
    /// on this (its only caller passes an owner in every phase).
    pub fn same_actor(&self, other: &Self) -> bool {
        self.user_id == other.user_id && self.device_id == other.device_id && self.owner_user_id == other.owner_user_id
    }
    /// Only an ownerless create Admission may waive requested-owner equality.
    /// Local validation requires an owner for every other staff check.
    /// Compare Disclosure with Effect too: an ownerless Admission matches any owner.
    pub fn same_actor_create(&self, other: &Self) -> bool {
        self.user_id == other.user_id
            && self.device_id == other.device_id
            && (self.requested_owner == other.requested_owner || self.requested_owner.is_none() || other.requested_owner.is_none())
    }
}

impl PlanGrant {
    pub fn same_actor(&self, other: &Self) -> bool {
        self.user_id == other.user_id && self.device_id == other.device_id
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Target<'a> {
    #[serde(rename = "type")]
    kind: std::borrow::Cow<'a, str>,
    id: std::borrow::Cow<'a, str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    auth_user_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    version: u32,
    request_id: String,
    decision: String,
    #[serde(deserialize_with = "present_option")]
    deny_reason: Option<DenyReason>,
    auth_installation_id: String,
    #[serde(deserialize_with = "present_option")]
    firm_id: Option<String>,
    #[serde(deserialize_with = "present_option")]
    user_id: Option<String>,
    #[serde(default)]
    owner_user_id: Option<String>,
    #[serde(deserialize_with = "present_option")]
    device_id: Option<String>,
    audience: String,
    product_installation_id: String,
    operation: String,
    phase: Phase,
    target: Target<'static>,
    policy_version: u32,
    decided_at: i64,
}

impl Decision {
    /// True when this is a well-formed reply from `issuer` to exactly this request. It does not say what was decided.
    fn answers(&self, request: &AuthCheck<'_>, issuer: &str) -> bool {
        self.version == 1
            // Accept policy versions 1 to 5; v5 adds the Draft staff audience.
            && matches!(self.policy_version, 1..=5)
            && self.decided_at > 0
            && self.auth_installation_id == issuer
            && self.request_id == request.request_id
            && self.audience == request.audience
            && self.product_installation_id == request.product_installation_id
            && self.operation == request.operation
            && self.phase == request.phase
            && &self.target == request.target
    }
}

fn present_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(deserializer)
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum DenyReason {
    NotAuthenticated,
    WrongAudience,
    Expired,
    DeviceRevoked,
    AccountDisabled,
    UnknownOperation,
    InvalidTarget,
    TargetUserInactive,
    NotPermitted,
}

/// Fixed issuer and product installation. The service credential never leaves
/// the private Auth connection. The commercial deployment ID stays in product
/// state and is distinct from these admission identifiers.
pub struct PlanAdmission {
    transport: Transport,
    credential: Secret,
    issuer: String,
    installation: String,
    product: PlanProduct,
}

impl PlanAdmission {
    pub fn new(
        server: Server,
        trust: &Trust,
        credential: Secret,
        issuer: String,
        installation: String,
        product: PlanProduct,
    ) -> Result<Self, AdmissionError> {
        let installation_id = |id: &str, prefix: &str| {
            id.strip_prefix(prefix).is_some_and(|suffix| suffix.len() == 32 && suffix.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        };
        if !installation_id(&issuer, "lpa_") || !installation_id(&installation, "lps_") || !crate::secret::is_hex64(credential.expose()) {
            return Err(AdmissionError::Unavailable);
        }
        let transport = Transport::new(server, trust).map_err(|_| AdmissionError::Unavailable)?;
        Ok(Self { transport, credential, issuer, installation, product })
    }

    /// Returns the local monotonic deadline for applying a successful decision.
    /// The recipient checks it at the effect or disclosure boundary.
    pub fn check(&self, subject: &str, activation: bool, phase: Phase, error_target: bool) -> Result<PlanGrant, AdmissionError> {
        if !crate::secret::is_hex64(subject) {
            return Err(AdmissionError::Denied);
        }
        if error_target && phase != Phase::Disclosure {
            return Err(AdmissionError::Unavailable);
        }
        let request_id = request_id()?;
        let operation = self.product.operation(activation);
        let target = Target {
            kind: if error_target { "operation_error" } else { "plan_installation" }.into(),
            id: self.installation.as_str().into(),
            auth_user_id: None,
        };
        let request = AuthCheck {
            request_id: &request_id,
            audience: self.product.audience(),
            product_installation_id: &self.installation,
            operation,
            phase,
            target: &target,
            subject_token: subject,
        };
        let started = Instant::now();
        let response: Decision = self.transport.plan_check(&self.credential, &request, BUDGET).map_err(|_| AdmissionError::Unavailable)?;
        let deadline = started + BUDGET;
        if Instant::now() >= deadline {
            return Err(AdmissionError::Unavailable);
        }
        let (user_id, device_id) = self.validate(response, &request)?;
        Ok(PlanGrant { deadline, user_id, device_id })
    }

    fn validate(&self, response: Decision, request: &AuthCheck<'_>) -> Result<(String, String), AdmissionError> {
        if !response.answers(request, &self.issuer) {
            return Err(AdmissionError::Unavailable);
        }
        match (response.decision.as_str(), response.deny_reason, response.firm_id, response.user_id, response.device_id) {
            ("allow", None, Some(firm), Some(user), Some(device)) if firm == "firm" && !user.is_empty() && !device.is_empty() => Ok((user, device)),
            ("deny", Some(_), None, None, None) => Err(AdmissionError::Denied),
            _ => Err(AdmissionError::Unavailable),
        }
    }
}

struct StaffAdmission {
    transport: Transport,
    credential: Secret,
    issuer: String,
    installation: String,
    audience: &'static str,
}
impl StaffAdmission {
    fn new(
        server: Server,
        trust: &Trust,
        credential: Secret,
        issuer: String,
        installation: String,
        audience: &'static str,
    ) -> Result<Self, AdmissionError> {
        let installation_id = |id: &str, prefix: &str| {
            id.strip_prefix(prefix).is_some_and(|suffix| suffix.len() == 32 && suffix.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        };
        if !installation_id(&issuer, "lpa_") || !installation_id(&installation, "lps_") || !crate::secret::is_hex64(credential.expose()) {
            return Err(AdmissionError::Unavailable);
        }
        Ok(Self { transport: Transport::new(server, trust).map_err(|_| AdmissionError::Unavailable)?, credential, issuer, installation, audience })
    }
    fn check<O: StaffOp>(
        &self,
        subject: &Secret,
        operation: O,
        phase: Phase,
        target_id: &str,
        owner: Option<&str>,
    ) -> Result<OwnedGrant, AdmissionError> {
        if !crate::secret::is_hex64(subject.expose()) || !plain_id(target_id) || owner.is_some_and(|id| !user_id(id)) {
            return Err(AdmissionError::Denied);
        }
        if operation.is_list() && target_id != self.installation {
            return Err(AdmissionError::Denied);
        }
        if operation.is_submission() && owner.is_none() {
            return Err(AdmissionError::Denied);
        }
        if !operation.is_create() && owner.is_none() {
            return Err(AdmissionError::Denied);
        }
        if operation.is_create() && owner.is_none() && phase != Phase::Admission {
            return Err(AdmissionError::Denied);
        }
        let request_id = request_id()?;
        let target = Target { kind: operation.kind().into(), id: target_id.into(), auth_user_id: owner.map(str::to_owned) };
        let request = AuthCheck {
            request_id: &request_id,
            audience: self.audience,
            product_installation_id: &self.installation,
            operation: operation.wire_op(),
            phase,
            target: &target,
            subject_token: subject.expose(),
        };
        let started = Instant::now();
        let response: Decision = self.transport.plan_check(&self.credential, &request, BUDGET).map_err(|_| AdmissionError::Unavailable)?;
        let deadline = started + BUDGET;
        if Instant::now() >= deadline {
            return Err(AdmissionError::Unavailable);
        }
        self.validate(response, &request, operation, owner, deadline)
    }
    fn validate<O: StaffOp>(
        &self,
        response: Decision,
        request: &AuthCheck<'_>,
        operation: O,
        owner: Option<&str>,
        deadline: Instant,
    ) -> Result<OwnedGrant, AdmissionError> {
        if !response.answers(request, &self.issuer) {
            return Err(AdmissionError::Unavailable);
        }
        match (response.decision.as_str(), response.deny_reason, response.firm_id, response.user_id, response.device_id) {
            ("allow", None, Some(firm), Some(user), Some(device)) if firm == "firm" && user_id(&user) && !device.is_empty() => {
                let linked_owner = response.owner_user_id;
                let owner_ok = match owner {
                    Some(owner) if operation.is_submission() => user == owner && linked_owner.is_none(),
                    Some(owner) if user == owner => linked_owner.is_none(),
                    Some(owner) => linked_owner.as_deref() == Some(owner),
                    None => linked_owner.is_none(),
                };
                if !owner_ok {
                    return Err(AdmissionError::Unavailable);
                }
                Ok(OwnedGrant::new(deadline, user, device, linked_owner, owner.map(str::to_owned)))
            }
            ("deny", Some(_), None, None, None) if response.owner_user_id.is_none() => Err(AdmissionError::Denied),
            _ => Err(AdmissionError::Unavailable),
        }
    }
}
macro_rules! staff_admission {
    ($name:ident, $aud:literal) => {
        pub struct $name {
            inner: StaffAdmission,
        }
        impl $name {
            pub const AUDIENCE: &'static str = $aud;
            pub fn new(server: Server, trust: &Trust, credential: Secret, issuer: String, installation: String) -> Result<Self, AdmissionError> {
                Ok(Self { inner: StaffAdmission::new(server, trust, credential, issuer, installation, Self::AUDIENCE)? })
            }
        }
    };
}
staff_admission!(SignAdmission, "linchpin:sign:staff");
impl SignAdmission {
    pub fn check(
        &self,
        subject: &Secret,
        operation: SignOperation,
        phase: Phase,
        target_id: &str,
        owner: Option<&str>,
    ) -> Result<SignGrant, AdmissionError> {
        self.inner.check(subject, operation, phase, target_id, owner)
    }
}
/// Cap mirroring Auth's `MAX_LINKED_OWNERS`; over the cap is Unavailable, never truncated.
pub const MAX_LINKED_OWNERS: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedOwner {
    pub user_id: String,
    pub display_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkedOwnersWire {
    owners: Vec<LinkedOwnerWire>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkedOwnerWire {
    user_id: String,
    display_name: String,
}

fn validate_linked_owners(reply: LinkedOwnersWire) -> Result<Vec<LinkedOwner>, AdmissionError> {
    if reply.owners.len() > MAX_LINKED_OWNERS || reply.owners.iter().any(|o| !user_id(&o.user_id) || o.display_name.is_empty()) {
        return Err(AdmissionError::Unavailable);
    }
    Ok(reply.owners.into_iter().map(|o| LinkedOwner { user_id: o.user_id, display_name: o.display_name }).collect())
}

staff_admission!(DraftAdmission, "linchpin:draft:staff");
impl DraftAdmission {
    pub fn check(
        &self,
        subject: &Secret,
        operation: DraftOperation,
        phase: Phase,
        target_id: &str,
        owner: Option<&str>,
    ) -> Result<DraftGrant, AdmissionError> {
        self.inner.check(subject, operation, phase, target_id, owner)
    }
    /// Owners with a live Draft link to this subject. Grants no access; each
    /// list still passes its own admission check. Any transport failure —
    /// including a 404 from an Auth without this route — is `Unavailable`,
    /// never an empty list.
    pub fn linked_owners(&self, subject: &Secret) -> Result<Vec<LinkedOwner>, AdmissionError> {
        if !crate::secret::is_hex64(subject.expose()) {
            return Err(AdmissionError::Denied);
        }
        let reply: LinkedOwnersWire = self
            .inner
            .transport
            .draft_linked_owners(&self.inner.credential, &self.inner.installation, subject)
            .map_err(|_| AdmissionError::Unavailable)?
            .ok_or(AdmissionError::Unavailable)?;
        validate_linked_owners(reply)
    }
}

/// Auth audiences for the External Plugins service.
pub const PLUGINS_MANAGEMENT_AUDIENCE: &str = "linchpin:plugins:management";
pub const PLUGINS_STAFF_AUDIENCE: &str = "linchpin:plugins:staff";

#[derive(Clone, Copy)]
pub enum PluginOperation {
    Inspect,
    Manage,
    List,
    Run,
}

impl PluginOperation {
    fn wire(self) -> &'static str {
        match self {
            Self::Inspect => "plugins.inspect",
            Self::Manage => "plugins.manage",
            Self::List => "plugins.list",
            Self::Run => "plugins.run",
        }
    }

    fn staff(self) -> bool {
        matches!(self, Self::List | Self::Run)
    }
}

pub struct PluginAdmission {
    transport: Transport,
    management: Secret,
    staff: Secret,
    issuer: String,
    installation: String,
}

impl PluginAdmission {
    pub fn new(
        server: Server,
        trust: &Trust,
        management: Secret,
        staff: Secret,
        issuer: String,
        installation: String,
    ) -> Result<Self, AdmissionError> {
        if !issuer.strip_prefix("lpa_").is_some_and(user_id)
            || !installation.strip_prefix("lps_").is_some_and(user_id)
            || ![&management, &staff].iter().all(|secret| crate::secret::is_hex64(secret.expose()))
        {
            return Err(AdmissionError::Unavailable);
        }
        let transport = Transport::new(server, trust).map_err(|_| AdmissionError::Unavailable)?;
        Ok(Self { transport, management, staff, issuer, installation })
    }

    /// Returns the current firm user's ID from an audience-bound admission decision.
    pub fn check(&self, subject: &str, operation: PluginOperation, phase: Phase) -> Result<String, AdmissionError> {
        if !crate::secret::is_hex64(subject) {
            return Err(AdmissionError::Denied);
        }
        let (audience, credential) =
            if operation.staff() { (PLUGINS_STAFF_AUDIENCE, &self.staff) } else { (PLUGINS_MANAGEMENT_AUDIENCE, &self.management) };
        let request_id = request_id()?;
        let target = Target { kind: "plan_installation".into(), id: self.installation.as_str().into(), auth_user_id: None };
        let request = AuthCheck {
            request_id: &request_id,
            audience,
            product_installation_id: &self.installation,
            operation: operation.wire(),
            phase,
            target: &target,
            subject_token: subject,
        };
        check_actor(&self.transport, credential, &self.issuer, &request)
    }
}

/// Staff identity and installation binding for a Register matter read.
/// Register must independently check company membership and matter access.
pub const REGISTER_STAFF_AUDIENCE: &str = "linchpin:register:staff";

pub struct RegisterAdmission {
    inner: StaffAdmission,
}

pub struct RegisterGrant {
    pub deadline: Instant,
    pub user_id: String,
    pub device_id: String,
    target: String,
}

impl RegisterGrant {
    /// Both decisions must name the same person, device and exact matter.
    pub fn same_actor(&self, other: &Self) -> bool {
        self.user_id == other.user_id && self.device_id == other.device_id && self.target == other.target
    }
}

impl RegisterAdmission {
    pub fn new(server: Server, trust: &Trust, credential: Secret, issuer: String, installation: String) -> Result<Self, AdmissionError> {
        Ok(Self { inner: StaffAdmission::new(server, trust, credential, issuer, installation, REGISTER_STAFF_AUDIENCE)? })
    }

    pub fn check_matter(&self, subject: &Secret, phase: Phase, company: &str, matter: &str) -> Result<RegisterGrant, AdmissionError> {
        if phase == Phase::Effect || !crate::secret::is_hex64(subject.expose()) || !user_id(company) || !register_matter_id(matter) {
            return Err(AdmissionError::Denied);
        }
        let target_id = format!("{company}:{matter}");
        let target = Target { kind: "register_matter".into(), id: target_id.as_str().into(), auth_user_id: None };
        let request = AuthCheck {
            request_id: &request_id()?,
            audience: REGISTER_STAFF_AUDIENCE,
            product_installation_id: &self.inner.installation,
            operation: "register.matter.read",
            phase,
            target: &target,
            subject_token: subject.expose(),
        };
        let started = Instant::now();
        let response: Decision =
            self.inner.transport.plan_check(&self.inner.credential, &request, BUDGET).map_err(|_| AdmissionError::Unavailable)?;
        let deadline = started + BUDGET;
        if Instant::now() >= deadline || !response.answers(&request, &self.inner.issuer) || response.owner_user_id.is_some() {
            return Err(AdmissionError::Unavailable);
        }
        match (response.decision.as_str(), response.deny_reason, response.firm_id, response.user_id, response.device_id) {
            ("allow", None, Some(firm), Some(user), Some(device)) if firm == "firm" && user_id(&user) && !device.is_empty() => {
                Ok(RegisterGrant { deadline, user_id: user, device_id: device, target: target_id })
            }
            ("deny", Some(_), None, None, None) => Err(AdmissionError::Denied),
            _ => Err(AdmissionError::Unavailable),
        }
    }
}

fn register_matter_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { *b == b'-' } else { matches!(b, b'0'..=b'9' | b'a'..=b'f') })
        && bytes.iter().any(|b| matches!(b, b'1'..=b'9' | b'a'..=b'f'))
}

pub const AI_AUDIENCE: &str = "linchpin:ai:management";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AiOperation {
    ReadProvider,
    ConnectProvider,
    DisconnectProvider,
    UpdateModel,
    TestModel,
}

impl AiOperation {
    fn wire(self) -> &'static str {
        match self {
            Self::ReadProvider => "ai.provider.read",
            Self::ConnectProvider => "ai.provider.connect",
            Self::DisconnectProvider => "ai.provider.disconnect",
            Self::UpdateModel => "ai.model.update",
            Self::TestModel => "ai.model.test",
        }
    }
}

pub struct AiAdmission {
    transport: Transport,
    credential: Secret,
    issuer: String,
    installation: String,
}

impl AiAdmission {
    pub fn new(server: Server, trust: &Trust, credential: Secret, issuer: String, installation: String) -> Result<Self, AdmissionError> {
        if !issuer.strip_prefix("lpa_").is_some_and(user_id)
            || !installation.strip_prefix("lps_").is_some_and(user_id)
            || !crate::secret::is_hex64(credential.expose())
        {
            return Err(AdmissionError::Unavailable);
        }
        let transport = Transport::new(server, trust).map_err(|_| AdmissionError::Unavailable)?;
        Ok(Self { transport, credential, issuer, installation })
    }

    pub fn check_test(&self, subject: &Secret, phase: Phase) -> Result<String, AdmissionError> {
        self.check_management(subject, phase, AiOperation::TestModel)
    }
    pub fn check_management(&self, subject: &Secret, phase: Phase, operation: AiOperation) -> Result<String, AdmissionError> {
        if !crate::secret::is_hex64(subject.expose()) {
            return Err(AdmissionError::Denied);
        }
        let target = Target { kind: "ai_installation".into(), id: self.installation.as_str().into(), auth_user_id: None };
        let request = AuthCheck {
            request_id: &request_id()?,
            audience: AI_AUDIENCE,
            product_installation_id: &self.installation,
            operation: operation.wire(),
            phase,
            target: &target,
            subject_token: subject.expose(),
        };
        check_actor(&self.transport, &self.credential, &self.issuer, &request)
    }
}

fn check_actor(transport: &Transport, credential: &Secret, issuer: &str, request: &AuthCheck<'_>) -> Result<String, AdmissionError> {
    let started = Instant::now();
    let response: Decision = transport.plan_check(credential, request, BUDGET).map_err(|_| AdmissionError::Unavailable)?;
    if started.elapsed() >= BUDGET || !response.answers(request, issuer) || response.owner_user_id.is_some() {
        return Err(AdmissionError::Unavailable);
    }
    match (response.decision.as_str(), response.deny_reason, response.firm_id, response.user_id, response.device_id) {
        ("allow", None, Some(firm), Some(user), Some(device)) if firm == "firm" && user_id(&user) && !device.is_empty() => Ok(user),
        ("deny", Some(_), None, None, None) => Err(AdmissionError::Denied),
        _ => Err(AdmissionError::Unavailable),
    }
}

fn plain_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn user_id(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Serialize)]
struct AuthCheck<'a> {
    request_id: &'a str,
    audience: &'a str,
    product_installation_id: &'a str,
    operation: &'a str,
    phase: Phase,
    target: &'a Target<'a>,
    subject_token: &'a str,
}

fn request_id() -> Result<String, AdmissionError> {
    use std::fmt::Write as _;
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| AdmissionError::Unavailable)?;
    let mut id = String::with_capacity(32);
    for byte in bytes {
        write!(&mut id, "{byte:02x}").map_err(|_| AdmissionError::Unavailable)?;
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn linked_owners_reply_validation() {
        let owner = |id: &str, name: &str| LinkedOwnerWire { user_id: id.into(), display_name: name.into() };
        let good = validate_linked_owners(LinkedOwnersWire { owners: vec![owner(&"a".repeat(32), "Ada")] }).unwrap();
        assert_eq!(good, vec![LinkedOwner { user_id: "a".repeat(32), display_name: "Ada".into() }]);
        assert!(matches!(validate_linked_owners(LinkedOwnersWire { owners: vec![owner("not-hex", "Ada")] }), Err(AdmissionError::Unavailable)));
        assert!(matches!(validate_linked_owners(LinkedOwnersWire { owners: vec![owner(&"a".repeat(32), "")] }), Err(AdmissionError::Unavailable)));
        assert!(matches!(
            validate_linked_owners(LinkedOwnersWire { owners: (0..33).map(|_| owner(&"a".repeat(32), "Ada")).collect() }),
            Err(AdmissionError::Unavailable)
        ));
        // Unknown fields are rejected at deserialization (deny_unknown_fields).
        assert!(serde_json::from_str::<LinkedOwnersWire>(r#"{"owners":[],"extra":1}"#).is_err());
        assert!(serde_json::from_str::<LinkedOwnersWire>(r#"{"owners":[{"user_id":"a","display_name":"Ada","email":"x"}]}"#).is_err());
    }

    #[test]
    fn draft_operations_have_the_contract_wire_names_and_targets() {
        let cases = [
            (DraftOperation::DocumentCreate, "draft.document.create", "draft_document", true),
            (DraftOperation::DocumentSave, "draft.document.save", "draft_document", false),
            (DraftOperation::DocumentRead, "draft.document.read", "draft_document", false),
            (DraftOperation::DocumentList, "draft.document.list", "draft_installation", false),
            (DraftOperation::DocumentExport, "draft.document.export", "draft_document", false),
            (DraftOperation::DocumentDelete, "draft.document.delete", "draft_document", false),
            (DraftOperation::DocumentRecover, "draft.document.recover", "draft_document", false),
            (DraftOperation::ProceedingCreate, "draft.proceeding.create", "draft_proceeding", true),
            (DraftOperation::ProceedingSave, "draft.proceeding.save", "draft_proceeding", false),
            (DraftOperation::ProceedingRead, "draft.proceeding.read", "draft_proceeding", false),
            (DraftOperation::ProceedingList, "draft.proceeding.list", "draft_installation", false),
            (DraftOperation::ProceedingDelete, "draft.proceeding.delete", "draft_proceeding", false),
        ];
        for (op, wire, kind, create) in cases {
            assert_eq!(op.wire(), wire);
            assert_eq!(op.target_kind(), kind);
            assert_eq!(op.create(), create);
            assert!(!op.is_submission());
        }
        assert!(DraftOperation::DocumentList.list() && DraftOperation::ProceedingList.list());
    }

    fn draft_client(transport: Transport) -> DraftAdmission {
        let mut client = DraftAdmission::new(
            Server::parse("https://127.0.0.1/").unwrap(),
            &Trust::Platform,
            Secret::new("a".repeat(64)),
            "lpa_00000000000000000000000000000001".into(),
            "lps_00000000000000000000000000000002".into(),
        )
        .unwrap();
        client.inner.transport = transport;
        client
    }

    fn create_grant(phase: Phase, owner: Option<&str>) -> DraftGrant {
        let (transport, listener) = crate::transport::tests::loopback();
        let client = draft_client(transport);
        let server = crate::transport::tests::respond(listener, 200, |request| {
            let mut response = request.clone();
            response.as_object_mut().unwrap().remove("subject_token");
            for (key, value) in json!({
                "decision": "allow", "deny_reason": null, "auth_installation_id": "lpa_00000000000000000000000000000001",
                "firm_id": "firm", "user_id": "a".repeat(32), "device_id": "device", "policy_version": 5, "decided_at": 1,
                "owner_user_id": request["target"]["auth_user_id"].as_str().filter(|id| *id != "a".repeat(32)),
            })
            .as_object()
            .unwrap()
            {
                response[key] = value.clone();
            }
            response.to_string()
        });
        let result = client.check(&Secret::new("b".repeat(64)), DraftOperation::DocumentCreate, phase, "document", owner).unwrap();
        let (head, request) = server.join().unwrap();
        assert!(head.starts_with("POST /internal/v1/admission/check "));
        assert_eq!(request["target"]["type"], "draft_document");
        result
    }

    #[test]
    fn same_actor_create_waives_owner_only_for_ownerless_create() {
        let admission = create_grant(Phase::Admission, None);
        let self_effect = create_grant(Phase::Effect, Some(&"a".repeat(32)));
        let self_disclosure = create_grant(Phase::Disclosure, Some(&"a".repeat(32)));
        let linked_effect = create_grant(Phase::Effect, Some(&"b".repeat(32)));
        let linked_disclosure = create_grant(Phase::Disclosure, Some(&"b".repeat(32)));
        assert!(admission.same_actor_create(&self_effect));
        assert!(admission.same_actor_create(&linked_effect));
        assert!(linked_effect.same_actor_create(&admission));
        assert!(!admission.same_actor(&linked_effect), "Sign comparison stays strict");
        assert!(self_effect.same_actor_create(&self_disclosure));
        assert!(linked_effect.same_actor_create(&linked_disclosure));
        assert!(self_effect.same_actor(&self_disclosure));
        assert!(linked_effect.same_actor(&linked_disclosure));
        assert!(!self_effect.same_actor(&linked_disclosure));
        let other_owner = create_grant(Phase::Disclosure, Some(&"c".repeat(32)));
        assert!(!linked_effect.same_actor_create(&other_owner));
        assert!(!self_effect.same_actor_create(&linked_disclosure), "self to linked owner must fail");
        assert!(!linked_effect.same_actor_create(&self_disclosure), "linked to self owner must fail");
        let mut other_device = create_grant(Phase::Effect, Some(&"b".repeat(32)));
        other_device.device_id = "other-device".into();
        assert!(!admission.same_actor_create(&other_device));
        other_device.user_id = "other-user".into();
        other_device.device_id = admission.device_id.clone();
        assert!(!admission.same_actor_create(&other_device));
    }

    #[test]
    fn draft_check_without_required_owner_sends_no_request() {
        let (transport, listener) = crate::transport::tests::loopback();
        let client = draft_client(transport);
        for op in [
            DraftOperation::DocumentCreate,
            DraftOperation::DocumentSave,
            DraftOperation::DocumentRead,
            DraftOperation::DocumentList,
            DraftOperation::DocumentExport,
            DraftOperation::DocumentDelete,
            DraftOperation::DocumentRecover,
            DraftOperation::ProceedingCreate,
            DraftOperation::ProceedingSave,
            DraftOperation::ProceedingRead,
            DraftOperation::ProceedingList,
            DraftOperation::ProceedingDelete,
        ] {
            for phase in [Phase::Admission, Phase::Effect, Phase::Disclosure] {
                if op.create() && phase == Phase::Admission {
                    continue;
                }
                let target = if op.list() { client.inner.installation.as_str() } else { "document" };
                assert!(
                    matches!(client.check(&Secret::new("b".repeat(64)), op, phase, target, None), Err(AdmissionError::Denied)),
                    "{op:?} {phase:?}"
                );
                assert_eq!(listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock, "local denial must send no request");
            }
        }
    }

    #[test]
    fn register_admission_checks_exact_target_and_local_input() {
        let issuer = "lpa_00000000000000000000000000000001";
        let installation = "lps_00000000000000000000000000000002";
        let company = "a".repeat(32);
        let matter = "01234567-89ab-cdef-0123-456789abcdef";
        for case in ["allow", "deny", "target", "issuer", "audience", "malformed"] {
            let (transport, listener) = crate::transport::tests::loopback();
            let client = RegisterAdmission {
                inner: StaffAdmission {
                    transport,
                    credential: Secret::new("a".repeat(64)),
                    issuer: issuer.into(),
                    installation: installation.into(),
                    audience: REGISTER_STAFF_AUDIENCE,
                },
            };
            let server = crate::transport::tests::respond(listener, 200, move |req| {
                assert_eq!(req["target"]["type"], "register_matter");
                assert_eq!(req["target"]["id"], format!("{}:{}", "a".repeat(32), matter));
                assert_eq!(req["operation"], "register.matter.read");
                assert_eq!(req["phase"], "admission");
                if case == "malformed" {
                    return "{}".into();
                }
                let mut wire = json!({"version":1,"request_id":req["request_id"],"decision":"allow","deny_reason":null,
                    "auth_installation_id":issuer,"firm_id":"firm","user_id":"c".repeat(32),"device_id":"device","audience":REGISTER_STAFF_AUDIENCE,
                    "product_installation_id":installation,"operation":"register.matter.read","phase":"admission","target":req["target"],"policy_version":5,"decided_at":1});
                match case {
                    "deny" => {
                        wire["decision"] = json!("deny");
                        wire["deny_reason"] = json!("not_permitted");
                        for field in ["firm_id", "user_id", "device_id"] {
                            wire[field] = json!(null);
                        }
                    }
                    "target" => wire["target"]["id"] = json!("wrong"),
                    "issuer" => wire["auth_installation_id"] = json!("wrong"),
                    "audience" => wire["audience"] = json!("wrong"),
                    _ => {}
                }
                wire.to_string()
            });
            let result = client.check_matter(&Secret::new("b".repeat(64)), Phase::Admission, &company, matter);
            server.join().unwrap();
            match case {
                "allow" => {
                    let grant = result.unwrap();
                    assert_eq!(grant.user_id, "c".repeat(32));
                    assert_eq!(grant.device_id, "device");
                }
                "deny" => assert!(matches!(result, Err(AdmissionError::Denied))),
                _ => assert!(matches!(result, Err(AdmissionError::Unavailable))),
            }
        }
        let (transport, listener) = crate::transport::tests::loopback();
        listener.set_nonblocking(true).unwrap();
        let client = RegisterAdmission {
            inner: StaffAdmission {
                transport,
                credential: Secret::new("a".repeat(64)),
                issuer: issuer.into(),
                installation: installation.into(),
                audience: REGISTER_STAFF_AUDIENCE,
            },
        };
        for (phase, company, matter) in [
            (Phase::Effect, company.as_str(), matter),
            (Phase::Admission, "bad", matter),
            (Phase::Admission, company.as_str(), "00000000-0000-0000-0000-000000000000"),
        ] {
            assert!(matches!(client.check_matter(&Secret::new("b".repeat(64)), phase, company, matter), Err(AdmissionError::Denied)));
        }
        assert_eq!(listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
        let grant = |user: &str, device: &str, target: &str| RegisterGrant {
            deadline: Instant::now() + BUDGET,
            user_id: user.into(),
            device_id: device.into(),
            target: target.into(),
        };
        let first = grant("u", "device", "company:matter");
        assert!(first.same_actor(&grant("u", "device", "company:matter")));
        assert!(!first.same_actor(&grant("v", "device", "company:matter")));
        assert!(!first.same_actor(&grant("u", "other", "company:matter")));
        assert!(!first.same_actor(&grant("u", "device", "company:other")));
    }

    #[test]
    fn ai_test_requires_a_bound_decision() {
        let issuer = "lpa_00000000000000000000000000000001";
        let installation = "lps_00000000000000000000000000000002";
        for case in ["allow", "deny", "audience", "product_installation_id", "malformed", "timeout"] {
            let (transport, listener) = crate::transport::tests::loopback();
            let client = AiAdmission { transport, credential: Secret::new("a".repeat(64)), issuer: issuer.into(), installation: installation.into() };
            if case == "timeout" {
                // Keep the listener open without answering.
                assert_eq!(client.check_test(&Secret::new("b".repeat(64)), Phase::Effect), Err(AdmissionError::Unavailable));
                continue;
            }
            let server = crate::transport::tests::respond(listener, 200, move |req| {
                assert_eq!(req["target"]["type"], "ai_installation");
                assert_eq!(req["target"]["id"], installation);
                assert_eq!(req["operation"], "ai.model.test");
                if case == "malformed" {
                    return "{}".into();
                }
                let mut wire = json!({"version":1,"request_id":req["request_id"],"decision":"allow","deny_reason":null,
                "auth_installation_id":issuer,"firm_id":"firm","user_id":"c".repeat(32),"device_id":"device","audience":AI_AUDIENCE,
                "product_installation_id":installation,"operation":"ai.model.test","phase":"effect","target":req["target"],"policy_version":5,"decided_at":1});
                if case == "deny" {
                    wire["decision"] = json!("deny");
                    wire["deny_reason"] = json!("not_permitted");
                    for field in ["firm_id", "user_id", "device_id"] {
                        wire[field] = json!(null);
                    }
                } else if matches!(case, "audience" | "product_installation_id") {
                    wire[case] = json!("wrong");
                }
                wire.to_string()
            });
            let result = client.check_test(&Secret::new("b".repeat(64)), Phase::Effect);
            server.join().unwrap();
            assert_eq!(
                result,
                match case {
                    "allow" => Ok("c".repeat(32)),
                    "deny" => Err(AdmissionError::Denied),
                    _ => Err(AdmissionError::Unavailable),
                },
                "{case}"
            );
        }
    }

    #[test]
    fn linked_owners_public_client_checks_http_replies() {
        let owner = json!({"user_id": "a".repeat(32), "display_name": "Synthetic"});
        for (status, reply, valid) in [
            (200, json!({"owners": [owner.clone()]}).to_string(), true),
            (200, json!({"owners": []}).to_string(), true),
            (200, "not json".into(), false),
            (200, json!({"owners": [{"user_id": "bad", "display_name": "Synthetic"}]}).to_string(), false),
            (200, json!({"owners": [{"user_id": "a".repeat(32), "display_name": ""}]}).to_string(), false),
            (200, json!({"owners": [owner.clone()], "extra": true}).to_string(), false),
            (200, json!({"owners": [serde_json::json!({"user_id": "a".repeat(32), "display_name": "Synthetic", "email": "synthetic@example.invalid"})]}).to_string(), false),
            (200, json!({"owners": vec![owner.clone(); MAX_LINKED_OWNERS + 1]}).to_string(), false),
            // Valid JSON, so only the reply size limit refuses it.
            (200, json!({"owners": [{"user_id": "a".repeat(32), "display_name": "x".repeat(16 * 1024)}]}).to_string(), false),
            // A valid body must not hide the status of an Auth without the route.
            (404, json!({"owners": []}).to_string(), false),
            (404, String::new(), false),
            (404, json!({"error": "not_found"}).to_string(), false),
        ] {
            let (transport, listener) = crate::transport::tests::loopback();
            let client = draft_client(transport);
            let expected = if valid {
                let reply: LinkedOwnersWire = serde_json::from_str(&reply).unwrap();
                reply.owners.into_iter().map(|o| LinkedOwner { user_id: o.user_id, display_name: o.display_name }).collect()
            } else { Vec::new() };
            let server = crate::transport::tests::respond(listener, status, move |_| reply);
            let result = client.linked_owners(&Secret::new("b".repeat(64)));
            let (head, body) = server.join().unwrap();
            assert!(head.starts_with("POST /internal/v1/draft/linked-owners "));
            assert!(head.to_ascii_lowercase().contains(&format!("authorization: bearer {}", "a".repeat(64))));
            assert_eq!(body, json!({"product_installation_id": client.inner.installation, "subject_token": "b".repeat(64)}));
            if valid {
                assert_eq!(result.unwrap(), expected);
            } else {
                assert_eq!(result, Err(AdmissionError::Unavailable));
            }
        }
    }

    #[test]
    fn check_requires_matching_scope_fresh_identity_and_explicit_deny_fields() {
        let issuer = "lpa_00000000000000000000000000000001";
        let installation = "lps_00000000000000000000000000000002";
        let client = PlanAdmission::new(
            Server::parse("https://127.0.0.1/").unwrap(),
            &Trust::Platform,
            Secret::new("a".repeat(64)),
            issuer.to_owned(),
            installation.to_owned(),
            PlanProduct::Share,
        )
        .unwrap();
        let target = Target { kind: "plan_installation".into(), id: installation.into(), auth_user_id: None };
        let request = AuthCheck {
            request_id: "sample",
            audience: PlanProduct::Share.audience(),
            product_installation_id: installation,
            operation: "share.plan.read",
            phase: Phase::Disclosure,
            target: &target,
            subject_token: "synthetic",
        };
        let mut wire = json!({
            "version": 1, "request_id": "sample", "decision": "allow", "deny_reason": null,
            "auth_installation_id": issuer, "firm_id": "firm", "user_id": "synthetic-user", "device_id": "synthetic-device",
            "audience": request.audience, "product_installation_id": installation,
            "operation": request.operation, "phase":"disclosure", "target": target,
            "policy_version": 1, "decided_at": 1
        });
        assert!(client.validate(serde_json::from_value(wire.clone()).unwrap(), &request).is_ok());
        // Policies v2 (#285), v3 (#278) and v4 (Sign record operations) are accepted; an unknown version is refused.
        wire["policy_version"] = json!(2);
        assert!(client.validate(serde_json::from_value(wire.clone()).unwrap(), &request).is_ok());
        // v3 (#278) is accepted. Plan decisions never carry owner_user_id (link decisions only).
        wire["policy_version"] = json!(3);
        assert!(client.validate(serde_json::from_value(wire.clone()).unwrap(), &request).is_ok());
        wire["policy_version"] = json!(4);
        assert!(client.validate(serde_json::from_value(wire.clone()).unwrap(), &request).is_ok());
        wire["policy_version"] = json!(5);
        assert!(client.validate(serde_json::from_value(wire.clone()).unwrap(), &request).is_ok());
        wire["policy_version"] = json!(6);
        assert_eq!(client.validate(serde_json::from_value(wire.clone()).unwrap(), &request), Err(AdmissionError::Unavailable));
        wire["policy_version"] = json!(1);
        for (field, bad) in [
            ("auth_installation_id", json!("wrong")),
            ("firm_id", json!("other-firm")),
            ("phase", json!("effect")),
            ("operation", json!("share.plan.activate")),
        ] {
            let mut altered = wire.clone();
            altered[field] = bad;
            assert_eq!(client.validate(serde_json::from_value(altered).unwrap(), &request), Err(AdmissionError::Unavailable));
        }
        wire["decision"] = json!("deny");
        wire["deny_reason"] = json!("not_permitted");
        for field in ["firm_id", "user_id", "device_id"] {
            wire[field] = json!(null);
        }
        assert_eq!(client.validate(serde_json::from_value(wire.clone()).unwrap(), &request), Err(AdmissionError::Denied));
        wire.as_object_mut().unwrap().remove("user_id");
        assert!(serde_json::from_value::<Decision>(wire).is_err());
    }
}
