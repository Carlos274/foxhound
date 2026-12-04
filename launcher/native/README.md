# Motor PC

Launcher nativo em Rust para Windows, com seleção de builds Darner e Foxhound, perfis gráficos, pré-carregamento de shaders do Darner e histórico de desempenho. A interface usa egui e abre sem WebView2.

## Compilar

Com Rust para Windows e as ferramentas C++ da Microsoft disponíveis, execute na raiz do repositório:

```powershell
cargo build --release --locked --manifest-path launcher/native/Cargo.toml
```

Instale `launcher/native/target/release/motor-pc.exe` como `Motor PC.exe` em uma pasta própria. Crie a pasta `interface` ao lado do executável e copie para ela `darner-options.json` e `abrir-motor-pc.ps1`, disponíveis em `launcher/preview`. A capa e o ícone são incorporados na compilação.

## Usar com uma instalação existente

- **Darner personalizado:** em **Início**, clique em **Escolher .exe** e selecione seu executável do Darner na pasta de uma instalação compatível do jogo. O botão **Pré-carregar shaders e jogar** usa o compilador da build selecionada.
- **Foxhound:** as builds predefinidas procuram os respectivos perfis CMD em uma pasta `otimizacao-motor`, ao lado da pasta do Motor PC. O WPR também precisa do perfil de diagnóstico dessa instalação.
- **Diagnóstico:** o histórico usa os logs locais do Darner e do Motor PC. Os FPS do gráfico são os do motor antes da geração de quadros.

Esta branch distribui o código e os recursos da interface do launcher. Para rodar, use seus próprios executáveis, arquivos e dependências de uma instalação compatível.
