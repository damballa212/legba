#!/bin/bash

# Script de prueba rápida para el endpoint de IA
# Uso: ./test_ai.sh [guild_id]

GUILD_ID=${1:-"1314286221891207211"}
BASE_URL="http://localhost:8080"

echo "🧪 Probando endpoint de IA..."
echo "Guild ID: $GUILD_ID"
echo ""

echo "📡 Enviando request..."
curl -X POST "$BASE_URL/guilds/$GUILD_ID/ai/analyze-audit" \
  -H "Content-Type: application/json" \
  -d '{
    "analysis_type": "audit_analysis",
    "max_tokens": 1000,
    "temperature": 0.7
  }' \
  -w "\n\n⏱️  Status: %{http_code}\n⏱️  Tiempo: %{time_total}s\n" \
  -s | jq '.' 2>/dev/null || cat

echo ""
echo "✅ Prueba completada"
