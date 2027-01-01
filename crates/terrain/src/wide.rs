#[inline(always)]
pub(crate) fn wide(work: impl FnOnce()) {
    #[cfg(target_arch = "x86_64")]
    {
        #[target_feature(enable = "avx2")]
        fn with_avx2(work: impl FnOnce()) {
            work();
        }
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: the processor has just said it knows them.
            unsafe { with_avx2(work) };
            return;
        }
    }
    work();
}
