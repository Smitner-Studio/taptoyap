# The speech models, pinned and fetched by Nix (fixed-output derivations): nothing downloads at
# run time. All are transcribe.cpp GGUFs from huggingface.co/handy-computer, each at a commit
# (`rev`) so the URL cannot move, and checked against the sha256 of the file.
#
#   parakeet  NVIDIA Parakeet TDT 0.6B v3 (English, German and 23 more), CC-BY-4.0, Q8_0
#   whisper   OpenAI Whisper large-v3-turbo, MIT, Q5_K_M
#   cohere    Cohere Transcribe 2.0 Nano (English, German and 12 more), Apache-2.0, Q8_0
#
# `dir` is what the binary reads: `$TAPTOYAP_MODEL_DIR/parakeet.gguf`, `whisper.gguf` and `cohere.gguf`.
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
  cohere = fetch {
    repo = "cohere-transcribe-2.0-nano-gguf";
    rev = "e964315c3683c5c767418452ccce0819f455ac11";
    file = "cohere-transcribe-2.0-nano-Q8_0.gguf";
    sha256 = "2afb16bce03e75f2c25aefc3dbc0eaba8734a98a6ddb3bba50147d6b6fcbcd89";
  };
  onMac = [
    {
      name = "whisper.gguf";
      path = whisper;
    }
    {
      name = "cohere.gguf";
      path = cohere;
    }
  ];
in
{
  # The phone's model, by itself.
  inherit cohere;
  # What `nix develop` and the Mac app point at: all but Parakeet.
  devDir = pkgs.linkFarm "taptoyap-models-dev" onMac;
  dir = pkgs.linkFarm "taptoyap-models" (
    onMac
    ++ [
      {
        name = "parakeet.gguf";
        path = parakeet;
      }
    ]
  );
}
