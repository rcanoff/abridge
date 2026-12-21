use std::sync::Arc;

use crate::config::{ProviderRequest, ProviderResponse};

#[uniffi::export(callback_interface)]
pub trait ProviderBridge: Send + Sync {
  fn call_provider(&self, request: ProviderRequest) -> ProviderResponse;
}

/// The callback is shared, but every call (including aggregate searches) carries the authenticated scope.
pub(crate) struct ScopedProvider {
  pub bridge: Arc<dyn ProviderBridge>,
  pub reminder_list_ids: Option<Vec<String>>,
  pub calendar_ids: Option<Vec<String>>,
}

impl ProviderBridge for ScopedProvider {
  fn call_provider(&self, mut request: ProviderRequest) -> ProviderResponse {
    request.reminder_list_ids.clone_from(&self.reminder_list_ids);
    request.calendar_ids.clone_from(&self.calendar_ids);
    self.bridge.call_provider(request)
  }
}
