//! Futures made on the heap. In a debug build a poll frame holds every future made in it by value and shares no slot
//! between them; made here instead, they cost the caller's frame a pointer each. The engine's thread polls the
//! catch-up, a chat's sync inside it and the push and tick handlers above them in one stack.

/// The future `make` makes, on the heap.
pub(crate) fn on_heap<F: std::future::Future>(make: impl FnOnce() -> F) -> std::pin::Pin<Box<F>> {
    Box::pin(make())
}

#[cfg(test)]
mod tests {
    use super::on_heap;

    #[tokio::test]
    async fn the_boxed_future_gives_what_the_made_future_gives() {
        let value = 7;
        assert_eq!(on_heap(|| async move { value * 6 }).await, 42);
    }
}
