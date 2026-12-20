mod miri {
    use boa_macros::{Finalize, Trace};

    use super::super::{Harness, run_test};
    use crate::{Gc, GcBox, GcRefCell, force_collect};

    #[test]
    fn remark_skips_dead_list_but_marks_live_roots() {
        run_test(|| {
            use crate::{BOA_GC, Collector, Tracer};

            let live = Gc::new(1_u8);
            drop(Gc::new(2_u8));
            BOA_GC.with(|gc| {
                let gc = gc.borrow();
                let mut tracer = Tracer::new();
                let dead = Collector::mark_heap::<false>(&mut tracer, &gc.strongs, &[], &[]);
                assert_eq!(dead.strong.capacity(), 0);
                // Remove the root. Only its mark from the previous pass can
                // now keep this allocation out of the finalization list.
                drop(live);
                let dead = Collector::mark_heap::<true>(&mut tracer, &gc.strongs, &[], &[]);
                assert_eq!(dead.strong.len(), 1);
            });
            force_collect();
            Harness::assert_exact_bytes_allocated(size_of::<GcBox<u8>>());
            force_collect();
            Harness::assert_empty_gc();
        });
    }

    #[test]
    fn collection_marks_roots_created_by_finalizers() {
        use std::{cell::Cell, mem::ManuallyDrop};

        thread_local! {
            static ROOTS: Cell<Option<[Gc<u8>; 2]>> = const { Cell::new(None) };
        }

        #[derive(Trace)]
        struct Save(Gc<u8>);

        impl crate::Finalize for Save {
            fn finalize(&self) {
                // Outnumber the internal edge counted before finalization.
                ROOTS.set(Some([self.0.clone(), self.0.clone()]));
            }
        }

        run_test(|| {
            drop(Gc::new(Save(Gc::new(42))));
            force_collect();
            // Do not drop handles to a freed object if remarking regresses.
            let roots = ManuallyDrop::new(ROOTS.take().unwrap());
            Harness::assert_exact_bytes_allocated(size_of::<GcBox<u8>>());
            drop(ManuallyDrop::into_inner(roots));
            force_collect();
            Harness::assert_empty_gc();
        });
    }

    #[test]
    fn gc_basic_cell_allocation() {
        run_test(|| {
            let gc_cell = Gc::new(GcRefCell::new(16_u16));

            force_collect();
            Harness::assert_collections(1);
            Harness::assert_bytes_allocated();
            assert_eq!(*gc_cell.borrow_mut(), 16);
        });
    }

    #[test]
    fn gc_basic_pointer_alloc() {
        run_test(|| {
            let gc = Gc::new(16_u8);

            force_collect();
            Harness::assert_collections(1);
            Harness::assert_bytes_allocated();
            assert_eq!(*gc, 16);

            drop(gc);
            force_collect();
            Harness::assert_collections(2);
            Harness::assert_empty_gc();
        });
    }

    #[test]
    // Takes too long to finish in miri
    #[cfg_attr(miri, ignore)]
    fn gc_recursion() {
        run_test(|| {
            #[derive(Debug, Finalize, Trace)]
            struct S {
                i: usize,
                next: Option<Gc<S>>,
            }

            const SIZE: usize = size_of::<GcBox<S>>();
            const COUNT: usize = 1_000_000;

            let mut root = Gc::new(S { i: 0, next: None });
            for i in 1..COUNT {
                root = Gc::new(S {
                    i,
                    next: Some(root),
                });
            }

            Harness::assert_bytes_allocated();
            Harness::assert_exact_bytes_allocated(SIZE * COUNT);

            drop(root);
            force_collect();
            Harness::assert_empty_gc();
        });
    }
}
