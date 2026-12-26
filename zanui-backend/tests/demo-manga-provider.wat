;; Copyright (c) 2026 Metehan
;; SPDX-License-Identifier: MIT
;; See docs/licenses/provider-demo-MIT.txt
(module
  (memory (export "memory") 1)
  (data (i32.const 0) "{\22id\22:\22demo\22,\22name\22:\22Demo\22,\22version\22:\221.0.0\22,\22api_version\22:1}")
  (data (i32.const 128) "[{\22id\22:\22title-a\22,\22title\22:\22Demo\22,\22rating\22:\22all_ages\22}]")
  (data (i32.const 256) "[{\22id\22:\22chapter-a\22,\22label\22:\2212.5\22}]")
  (data (i32.const 384) "[{\22url\22:\22https://upload.wikimedia.org/wikipedia/commons/4/47/PNG_transparency_demonstration_1.png\22}]")
  (func (export "zanui_manifest") (result i64)
    (i64.const 61))
  (func (export "zanui_alloc") (param i32) (result i32)
    ;; One request per instance; the host writes at most 4096 bytes here.
    (i32.const 1024))
  (func (export "zanui_request") (param $ptr i32) (param $len i32) (result i64)
    (local $op i32)
    ;; This fixture gets compact host JSON and only inspects the first letter of `op`.
    (local.set $op (i32.load8_u offset=7 (local.get $ptr)))
    (if (i32.eq (local.get $op) (i32.const 115))
      (then (return (i64.or (i64.shl (i64.const 128) (i64.const 32)) (i64.const 53)))))
    (if (i32.eq (local.get $op) (i32.const 99))
      (then (return (i64.or (i64.shl (i64.const 256) (i64.const 32)) (i64.const 35)))))
    (i64.or (i64.shl (i64.const 384) (i64.const 32)) (i64.const 100)))
)
