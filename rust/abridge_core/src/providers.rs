use std::sync::Arc;

use crate::ActionApproval;
use crate::config::{ProviderRequest, ProviderResponse};

#[uniffi::export(callback_interface)]
pub trait ProviderBridge: Send + Sync {
  fn call_provider(&self, request: ProviderRequest) -> ProviderResponse;
}

/// Kept separate from read-only providers. A server without this trusted callback cannot
/// perform Ask actions. UniFFI requires explicit implementations of every callback method.
#[uniffi::export(callback_interface)]
pub trait ApprovalBridge: Send + Sync {
  /// Present on the server Mac. After approval, begin execution only once this ticket is ready
  /// and the host has rechecked live access; cancel on revocation or shutdown.
  fn request_approval(&self, ticket: Arc<ActionApproval>, preview_json: String);

  /// Native targets must be resolved, reviewed and checked at the point of mutation by the same adapter.
  fn call_with_approval(&self, request: ProviderRequest, ticket: Arc<ActionApproval>) -> ProviderResponse;
}

/// The callback is shared, but every call (including aggregate searches) carries the authenticated scope.
pub(crate) struct ScopedProvider {
  pub bridge: Arc<dyn ProviderBridge>,
  pub reminder_list_ids: Option<Vec<String>>,
  pub calendar_ids: Option<Vec<String>>,
  pub contact_ids: Option<Vec<String>>,
}

impl ScopedProvider {
  pub(crate) fn scoped(&self, mut request: ProviderRequest) -> ProviderRequest {
    request.reminder_list_ids.clone_from(&self.reminder_list_ids);
    request.calendar_ids.clone_from(&self.calendar_ids);
    request.contact_ids = if request.provider == "contacts" {
      self.contact_ids.clone()
    } else {
      None
    };
    request
  }
}

impl ProviderBridge for ScopedProvider {
  fn call_provider(&self, request: ProviderRequest) -> ProviderResponse {
    self.bridge.call_provider(self.scoped(request))
  }
}
