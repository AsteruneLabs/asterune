use crate::component::{Component, ComponentId, Registry};

pub trait Bundle: Copy + Send + Sync + 'static {
    fn component_ids(registry: &mut Registry, out: &mut Vec<ComponentId>);

    fn registered_ids(registry: &Registry, out: &mut Vec<ComponentId>) -> Option<()>;

    /// Writes row `row` of the chunk at `base`. `offsets` are the
    /// archetype's column offsets and `starts[k]` the first column of tuple
    /// element `k`.
    ///
    /// # Safety
    ///
    /// The chunk belongs to an archetype holding exactly these components,
    /// with room for `row`.
    unsafe fn write(&self, base: *mut u8, offsets: &[u32], starts: &[u16], row: usize);

    fn element_ptr(&self, k: usize, offset: usize) -> *const u8;
}

macro_rules! tuple_bundle {
    ($($name:ident $index:tt),+) => {
        impl<$($name: Component),+> Bundle for ($($name,)+) {
            fn component_ids(registry: &mut Registry, out: &mut Vec<ComponentId>) {
                $( out.push(registry.register::<$name>()); )+
            }

            fn registered_ids(registry: &Registry, out: &mut Vec<ComponentId>) -> Option<()> {
                $( out.push(registry.id_of::<$name>()?); )+
                Some(())
            }

            #[inline(always)]
            unsafe fn write(&self, base: *mut u8, offsets: &[u32], starts: &[u16], row: usize) {
                $(
                    // SAFETY: the caller's contract.
                    unsafe {
                        let start = *starts.get_unchecked($index) as usize;
                        self.$index.write_columns(base, offsets.get_unchecked(start..), row);
                    }
                )+
            }

            fn element_ptr(&self, k: usize, offset: usize) -> *const u8 {
                let base: *const u8 = match k {
                    $( $index => (&self.$index as *const $name).cast(), )+
                    _ => panic!("no tuple element {k}"),
                };
                base.wrapping_add(offset)
            }
        }
    };
}

tuple_bundle!(A 0);
tuple_bundle!(A 0, B 1);
tuple_bundle!(A 0, B 1, C 2);
tuple_bundle!(A 0, B 1, C 2, D 3);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4, F 5);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11);
