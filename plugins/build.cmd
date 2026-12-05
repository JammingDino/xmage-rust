@echo off
rem Builds the sample plugins for wasm32-wasip2 and copies them into rust\plugins\
rem (the directory config.toml [plugins] dir = "plugins" points to).
setlocal
set "HERE=%~dp0"
rustup target add wasm32-wasip2 >nul 2>&1
cargo build --release --target wasm32-wasip2 --manifest-path "%HERE%hello\Cargo.toml" || exit /b 1
copy /Y "%HERE%hello\target\wasm32-wasip2\release\hello.wasm" "%HERE%hello.wasm" >nul || exit /b 1
echo built %HERE%hello.wasm
