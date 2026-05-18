#!/bin/bash

# Script de verificación para Discord AI Admin
# Ejecuta todas las verificaciones de calidad del código

set -e

echo "🔍 Discord AI Admin - Verificación de Fase 2"
echo "=============================================="
echo ""

echo "📋 1. Verificando formato del código..."
cargo fmt -- --check
echo "✅ Formato correcto"
echo ""

echo "🧪 2. Ejecutando tests..."
cargo test --quiet
echo "✅ Tests pasando"
echo ""

echo "🔎 3. Ejecutando clippy..."
cargo clippy --all-targets --quiet -- -D warnings
echo "✅ Sin warnings"
echo ""

echo "🏗️  4. Verificando compilación..."
cargo check --all-targets --quiet
echo "✅ Compilación exitosa"
echo ""

echo "=============================================="
echo "✅ Todas las verificaciones pasaron!"
echo ""
echo "📊 Estadísticas:"
echo "  - Tests: $(cargo test --quiet 2>&1 | grep -c 'test result: ok')"
echo "  - Archivos Rust: $(find src -name '*.rs' | wc -l | tr -d ' ')"
echo "  - Líneas de código: $(find src -name '*.rs' -exec wc -l {} + | tail -1 | awk '{print $1}')"
echo ""
echo "🚀 Listo para ejecutar:"
echo "  cargo run"
