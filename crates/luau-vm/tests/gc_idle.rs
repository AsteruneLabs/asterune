use asterune_luau_vm::Vm;

#[test]
fn idle_frame_runs_deferred_major_gc() {
    let vm = Vm::new();
    unsafe {
        let l = vm.state();
        asterune_luau_vm::gc::full_gc(l);
        let collector = &mut (*(*l).global).gc;
        let heap = collector.totalbytes;
        collector.last_live = heap / 10 * 6;
        collector.major_threshold = heap / 10 * 12;
        let majors = collector.major_collections;

        collector.idle = false;
        asterune_luau_vm::gc::frame_boundary(l);
        let collector = &mut (*(*l).global).gc;
        assert_eq!(
            collector.major_collections, majors,
            "busy: the major collection waits"
        );

        let heap = collector.totalbytes;
        collector.last_live = heap / 10 * 6;
        collector.major_threshold = heap / 10 * 12;
        collector.idle = true;
        asterune_luau_vm::gc::frame_boundary(l);
        assert_eq!(
            (*(*l).global).gc.major_collections,
            majors + 1,
            "idle: it is taken now"
        );
    }
}

#[test]
fn busy_frame_defers_minor_gc() {
    let vm = Vm::new();
    unsafe {
        let l = vm.state();
        asterune_luau_vm::gc::full_gc(l);
        let collector = &mut (*(*l).global).gc;
        collector.idle = false;
        collector.major_threshold = usize::MAX / 2;
        let nursery = collector.nursery();
        collector.last_live = collector.totalbytes;
        collector.frame_mark = collector.totalbytes;
        collector.totalbytes += nursery / 5 * 3;
        let minors = collector.collections;
        asterune_luau_vm::gc::frame_boundary(l);
        let collector = &mut (*(*l).global).gc;
        assert_eq!(collector.collections, minors, "a heavy frame: not now");
        assert_eq!(collector.frame_mark, collector.totalbytes);

        collector.totalbytes += 64;
        asterune_luau_vm::gc::frame_boundary(l);
        assert_eq!(
            (*(*l).global).gc.collections,
            minors + 1,
            "the quiet frame after it collects"
        );
    }
}
