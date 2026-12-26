//! Shared row-index cache for playlist sorting and local search.
use super::*;

/// One entry per view. A weak owner invalidates the indices on page replacement
/// without keeping evicted tracks alive, even for equal-length rescans.
pub(crate) fn cached_order<K: Clone + Eq + 'static>(
    ctx: &mut Context, id: Id, page: Option<&Arc<Page>>, key: K, build: impl FnOnce() -> Vec<usize>,
) -> Rc<[usize]> {
    let Some(page) = page else { return build().into() };
    if let Some((owner, previous, rows)) = ctx.try_get::<(std::sync::Weak<Page>, K, Rc<[usize]>)>(id) {
        if previous == key && owner.as_ptr() == Arc::as_ptr(page) { return rows; }
    }
    let rows: Rc<[usize]> = build().into();
    ctx.set(id, (Arc::downgrade(page), key, rows.clone()));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn order_cache_tracks_query_and_page_identity() {
        let mut ctx = Context::new();
        let id = Id::new("order-test");
        let page = Arc::new(Page::Files(Vec::new()));
        let rows = cached_order(&mut ctx, id, Some(&page), 1, || vec![2, 0]);
        for _ in 0..120 {
            let hit = cached_order(&mut ctx, id, Some(&page), 1, || panic!("rebuilt unchanged order"));
            assert!(Rc::ptr_eq(&rows, &hit));
        }
        assert_eq!(&*cached_order(&mut ctx, id, Some(&page), 2, || vec![1]), &[1]);
        let replacement = Arc::new(Page::Files(Vec::new()));
        assert_eq!(&*cached_order(&mut ctx, id, Some(&replacement), 2, || vec![0]), &[0]);
        assert_eq!(Arc::strong_count(&replacement), 1);
    }
}
