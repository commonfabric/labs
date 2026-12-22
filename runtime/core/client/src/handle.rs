//! A shareable service interface to one authenticated session.

use crate::{
    Address, Client, ClientError, ClientResult, Described, Id, Json, Read, calls::Gesture,
};

/// Clones share a lease, request IDs, subscriptions, and interface cache.
/// A handle stays on its original session when its owner reconnects.
#[derive(Clone)]
pub struct ClientHandle(Client);

impl Client {
    /// Returns a handle for concurrent requests without borrowing the client.
    pub fn handle(&self) -> ClientHandle {
        let mut client = self.clone();
        client.auto_reconnect = false;
        ClientHandle(client)
    }
}

impl ClientHandle {
    /// Reports whether this lease and its transport remain open.
    pub fn is_connected(&self) -> bool {
        self.0.is_connected()
    }

    /// Discards interface metadata across this lease.
    pub fn clear_cache(&self) {
        self.0.clear_cache()
    }

    /// Resolves an address using the current access rights.
    pub async fn resolve(&self, address: &Address) -> ClientResult<Json> {
        self.0
            .clone()
            .resolve(address)
            .await
            .map_err(ClientError::classify)
    }

    /// Returns the visible interface after resolving the current plan.
    pub async fn describe(&self, address: &Address) -> ClientResult<Described> {
        self.0
            .clone()
            .describe_labeled(address)
            .await
            .map_err(ClientError::classify)
    }

    /// Returns a single view window in CLI JSON format.
    pub async fn read(&self, address: &Address, options: Read) -> ClientResult<Json> {
        self.0
            .clone()
            .read(address, options)
            .await
            .map_err(ClientError::classify)
    }

    /// Submits a journaled verb. The confirmation callback runs for reviewed actions.
    pub async fn call(
        &self,
        address: &Address,
        args: Json,
        id: Id,
        confirm: &mut impl FnMut(&Json) -> crate::Result<bool>,
    ) -> ClientResult<Json> {
        self.0
            .clone()
            .call_inner(address, args, id, Gesture::AsNeeded(None), confirm)
            .await
            .map(|v| v.json)
            .map_err(ClientError::classify)
    }

    /// Resends a journaled request within its retry window.
    pub async fn replay(&self, id: Id) -> ClientResult<Json> {
        self.0
            .clone()
            .replay(id)
            .await
            .map_err(ClientError::classify)
    }

    /// Queries the outcome of a journaled event.
    pub async fn outcome(&self, id: Id) -> ClientResult<Json> {
        self.0
            .clone()
            .outcome(id)
            .await
            .map_err(ClientError::classify)
    }

    /// Returns a baseline with native values and decoded labels.
    pub async fn read_typed(
        &self,
        address: &Address,
        options: Read,
    ) -> ClientResult<crate::TypedDelivery> {
        self.0.read_typed(address, options).await
    }

    /// Subscribes to a view on the same lease as concurrent requests.
    pub async fn follow_handle(
        &self,
        address: &Address,
        options: Read,
    ) -> ClientResult<crate::FollowHandle> {
        self.0.follow_handle(address, options).await
    }
}
