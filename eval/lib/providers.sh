#!/bin/bash
# LLM provider abstractions for quality scoring

call_llm() {
  local provider=$1
  local model=$2
  local prompt=$3
  
  case "$provider" in
    ollama)
      call_ollama "$model" "$prompt"
      ;;
    anthropic)
      call_anthropic "$model" "$prompt"
      ;;
    openai)
      call_openai "$model" "$prompt"
      ;;
    *)
      echo '{"score": 50, "reasoning": "Unknown provider"}'
      ;;
  esac
}

call_ollama() {
  local model=$1
  local prompt=$2
  local base_url="${OLLAMA_BASE_URL:-http://localhost:11434}"
  
  local response
  response=$(curl -s --max-time 60 "$base_url/api/generate" \
    -H "Content-Type: application/json" \
    -d "$(jq -n --arg model "$model" --arg prompt "$prompt" '{
      model: $model,
      prompt: $prompt,
      stream: false,
      format: "json"
    }')")
  
  echo "$response" | jq -r '.response // "{\"score\": 50}"' 2>/dev/null
}

call_anthropic() {
  local model=$1
  local prompt=$2
  local api_key="${ANTHROPIC_API_KEY:-}"
  
  if [[ -z "$api_key" ]]; then
    echo '{"score": 50, "reasoning": "No API key"}'
    return
  fi
  
  local response
  response=$(curl -s --max-time 60 "https://api.anthropic.com/v1/messages" \
    -H "Content-Type: application/json" \
    -H "x-api-key: $api_key" \
    -H "anthropic-version: 2023-06-01" \
    -d "$(jq -n --arg model "$model" --arg prompt "$prompt" '{
      model: $model,
      max_tokens: 500,
      messages: [{role: "user", content: $prompt}]
    }')")
  
  echo "$response" | jq -r '.content[0].text // "{\"score\": 50}"' 2>/dev/null
}

call_openai() {
  local model=$1
  local prompt=$2
  local api_key="${OPENAI_API_KEY:-}"
  
  if [[ -z "$api_key" ]]; then
    echo '{"score": 50, "reasoning": "No API key"}'
    return
  fi
  
  local response
  response=$(curl -s --max-time 60 "https://api.openai.com/v1/chat/completions" \
    -H "Content-Type: application/json" \
    -H "Authorization: Bearer $api_key" \
    -d "$(jq -n --arg model "$model" --arg prompt "$prompt" '{
      model: $model,
      messages: [{role: "user", content: $prompt}],
      response_format: {type: "json_object"}
    }')")
  
  echo "$response" | jq -r '.choices[0].message.content // "{\"score\": 50}"' 2>/dev/null
}
