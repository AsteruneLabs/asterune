use super::common;

use asterune_luau_vm::{Vm, string, table, value::Value};

#[test]
fn growing_mixed_tables_matches_old_jit_iteration() {
    let source = r#"
        local out = {}
        for seed = 1, 64 do
            local t = {}
            for i = 1, seed % 19 + 1 do t['key' .. i] = i end
            if seed % 2 == 0 then t.key1 = nil end
            if seed % 3 == 0 then t[17] = 170; t[65] = 650 end
            t[0] = 42
            for n = 1, 128 do
                t[n] = n
                if n == 8 or n == 32 or n == 128 then
                    t['later' .. n] = n
                    out[#out + 1] = '#' .. #t
                    for k, v in t do out[#out + 1] = k .. '=' .. v end
                end
            end
        end
        -- Small collision-free records take the in-place hash reuse path.
        for seed = 1, 32 do
            local t = {a=1, b=2, c=3, d=4, e=5, f=6, g=7, h=8}
            for n = 1, seed do t[n] = n end
            t.extra = 99
            for k, v in t do out[#out + 1] = k .. '=' .. v end
        end
        return table.concat(out, ';')
    "#;
    let oracle: String = mlua::Lua::new().load(source).eval().unwrap();
    let printing = format!("print((function() {source} end)())");
    for opt in [0, 2] {
        assert_eq!(
            common::run_with(&printing, opt, true).unwrap(),
            oracle.clone() + "\n"
        );
    }
}

#[test]
fn failed_array_growth_preserves_table() {
    let vm = Vm::new();
    unsafe {
        let l = vm.state();
        for hash in [false, true] {
            let t = table::new(l, 4, if hash { 8 } else { 0 }).unwrap();
            for n in 1..=4 {
                *table::setnum(l, t, n).unwrap() = Value::number(n as f64);
            }
            if hash {
                for key in ["a", "b", "c", "d", "e", "f", "g", "h"] {
                    let key = string::new_str(l, key).unwrap();
                    *table::setstr(l, t, key).unwrap() = Value::number(42.0);
                }
            }
            let array = (*t).array;
            let node = (*t).node;
            let lastfree = (*t).lastfree;
            (*(*l).global).gc.block_limit = 128;
            assert!(table::resizearray(l, t, 64).is_err());
            (*(*l).global).gc.block_limit = usize::MAX;
            assert_eq!((*t).array, array);
            assert_eq!((*t).node, node);
            assert_eq!((*t).lastfree, lastfree);
            assert_eq!((*t).sizearray, 4);
            for n in 1..=4 {
                assert_eq!((*table::getnum(t, n)).n(), n as f64);
            }
            table::resizearray(l, t, 64).unwrap();
            assert_eq!((*t).node, node);
            for n in 5..=64 {
                assert!((*table::getnum(t, n)).is_nil());
            }
        }
    }
}
