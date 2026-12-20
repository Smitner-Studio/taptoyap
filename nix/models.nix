# The speech models, pinned and fetched by Nix (fixed-output derivations): nothing downloads at
# run time. Both are transcribe.cpp GGUFs from huggingface.co/handy-computer, each at a commit
# (`rev`) so the URL cannot move, and checked against the sha256 of the file.
#
#   parakeet  NVIDIA Parakeet TDT 0.6B v3 (English, German and 23 more), CC-BY-4.0, Q8_0
#   whisper   OpenAI Whisper large-v3-turbo, MIT, Q5_K_M
#
# `dir` is what the binary reads: `$TAPTOYAP_MODEL_DIR/parakeet.gguf` and `whisper.gguf`.
{ pkgs }:
let
  fetch =
    {
      repo,
      rev,
      file,
      sha256,
    }:
    pkgs.fetchurl {
      url = "https://huggingface.co/handy-computer/${repo}/resolve/${rev}/${file}";
      inherit sha256;
    };
  parakeet = fetch {
    repo = "parakeet-tdt-0.6b-v3-gguf";
    rev = "d8d8c32cb2017c57e5307767343e97870f8a7f53";
    file = "parakeet-tdt-0.6b-v3-Q8_0.gguf";
    sha256 = "5859f77944efcd8eafa23a6350731960b2b55b2203df51f319665c807d802cc7";
  };
  whisper = fetch {
    repo = "whisper-large-v3-turbo-gguf";
    rev = "18ada752005f5fddef499256f9a458d0b37a203a";
    file = "whisper-large-v3-turbo-Q5_K_M.gguf";
    sha256 = "06fc9923c09fb3ae878ea12c34d1be3ed18fad039ab14b4b045c7b6c40af56b2";
  };
in
{
  # What `nix develop` points at: the default engine's model (Whisper) alone.
  devDir = pkgs.linkFarm "taptoyap-models-dev" [
    {
      name = "whisper.gguf";
      path = whisper;
    }
  ];
  dir = pkgs.linkFarm "taptoyap-models" [
    {
      name = "parakeet.gguf";
      path = parakeet;
    }
    {
      name = "whisper.gguf";
      path = whisper;
    }
  ];
}
