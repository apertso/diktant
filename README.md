<h1 align="center">Diktant</h1>

<p align="center">
  <strong>Switch languages and correct yourself in the same breath.</strong><br>
  Open-source voice typing for Windows, macOS and Android.
</p>

<p align="center">
  <a href="demo.gif"><img src="demo.gif" width="800" alt="Diktant turns “Hola, Ana. We land at six… sorry, seven.” into “Hola, Ana. We land at seven.” and uses a saved spelling for GitHub in an English and French message."></a>
</p>

🎙️ **Dictate and clean up text for free.** No account, subscription or weekly word limit.

For the best quality, we recommend **bringing your own API keys (BYOK)**. Use Azure for speech recognition, Groq for text cleanup, or both. Provider fees may apply.

- 🔒 **Private by default.** When you dictate offline, your audio stays on your device.
- 🌍 **14 languages offline.** Cohere Nano automatically detects which language you’re speaking.
- ☁️ **[65 languages online](https://learn.microsoft.com/en-us/azure/ai-services/speech-service/mai-transcribe#language-support).** Use your own Azure key and pay as you go.
- ✨ **Text cleanup.** Remove false starts, fix punctuation and turn spoken lists into numbered steps.
- 🔄 **Encrypted sync.** Save a tricky spelling on your phone and use it on your laptop. Diktant never syncs recordings or transcripts.

### ⚡ Small and fast

| Windows | macOS | Android |
|:---:|:---:|:---:|
| 7.9 MB | 3.4 MB | 5.5 MB |

App sizes are approximate. Diktant downloads offline models separately.

In a Windows benchmark with 16 synthetic clips, GigaAM finished transcribing an average of **302 ms** after each clip ended.

### Choose how you dictate

|  | GigaAM v4 | Cohere Nano | Azure |
|---|:---:|:---:|:---:|
| Offline | ✅ | ✅ | — |
| Languages | 2 | 14 | 65 |
| Cost | Free | Free | Pay as you go |
| Model download | 249 MB | 573–590 MB | None |

Choose a model in **Settings → Speech recognition**.

<details>
<summary>Supported languages and hardware</summary>

**GigaAM v4** supports Russian and English.

**[Cohere Nano](https://huggingface.co/gn64/cohere-transcribe-2-nano-onnx-int8)** automatically detects Arabic, Chinese, Dutch, English, French, German, Greek, Italian, Japanese, Korean, Polish, Portuguese, Spanish and Vietnamese.

The one-time Cohere download is about **573 MB** on Android ARM64 and Apple silicon Macs, or **590 MB** on Windows x64 including ONNX Runtime.

</details>

### Choose how you clean up text

Say “Let’s meet on Tuesday, sorry, Thursday at noon” and get **“Let’s meet on Thursday at noon.”**

| Cleanup option | Model | Available on |
|---|---|---|
| Groq (BYOK) | Qwen 3.8 27B | Windows, macOS and Android |
| Ollama | Gemma 4 E2B | Windows and macOS |
| On this phone | Murmur LFM3 1.7B | Supported Android phones |

You can pair any speech model with Groq. Only the transcript goes to Groq, so you can keep your audio private by using offline speech recognition.

Go to **Settings → Text cleanup** to choose an editor or turn AI editing off.
