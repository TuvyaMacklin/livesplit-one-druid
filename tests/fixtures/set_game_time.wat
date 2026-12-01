(module
  (import "env" "timer_set_game_time" (func $set (param i64 i32)))
  (memory (export "memory") 1)
  (func (export "update") (call $set (i64.const 999) (i32.const 0)))
)
