local make = oslo.make

make.recipe { name = "build", desc = "build halo workspace",
  run = function() sh.cargo("build", "--workspace", "--all-targets") end }
make.alias("b", "build")

make.recipe { name = "wasm", desc = "build optimized halo-web WASM bundle into dist/",
  run = function()
    sh.cargo("build", "--profile", "wasm-release", "-p", "halo-web", "--target", "wasm32-unknown-unknown")
    sh.mkdir("-p", "dist")
    sh["wasm-bindgen"]("--target", "web", "--no-typescript", "--out-dir", "dist",
      "target/wasm32-unknown-unknown/wasm-release/halo-web.wasm")
    sh["wasm-opt"]("-Oz", "--enable-bulk-memory", "--enable-nontrapping-float-to-int",
      "-o", "dist/halo-web_bg.wasm.opt", "dist/halo-web_bg.wasm")
    sh.mv("dist/halo-web_bg.wasm.opt", "dist/halo-web_bg.wasm")
    sh.brotli("-f", "-q", "11", "dist/halo-web_bg.wasm", "dist/halo-web.js")
  end }

make.recipe { name = "test", desc = "run unit and integration test suites across workspace",
  run = function() sh.cargo("test", "--workspace", "--all-targets") end }
make.alias("t", "test")

make.recipe { name = "check", desc = "type-check workspace crates",
  run = function()
    sh.cargo("check", "--workspace", "--all-targets")
    sh.cargo("check", "-p", "halo-web", "--target", "wasm32-unknown-unknown")
  end }

make.recipe { name = "clippy", desc = "lint workspace with warnings denied",
  run = function()
    sh.cargo("clippy", "--workspace", "--all-targets", "--", "-Dwarnings")
    sh.cargo("clippy", "-p", "halo-web", "--target", "wasm32-unknown-unknown", "--", "-Dwarnings")
  end }

make.recipe { name = "check-themes", desc = "check halo-web WASM with only Veco and Info",
  run = function()
    sh.cargo("check", "--package", "halo-web", "--no-default-features",
      "--features", "plugin-veco,plugin-info", "--target", "wasm32-unknown-unknown")
  end }

make.recipe { name = "fmt", desc = "format Rust sources",
  run = function() sh.cargo("fmt", "--all") end }

make.recipe { name = "fmt-check", desc = "check Rust formatting",
  run = function() sh.cargo("fmt", "--all", "--", "--check") end }

make.recipe { name = "verify", desc = "all local Rust gates",
  deps = { "fmt-check", "check", "test", "clippy" } }
make.alias("v", "verify")
