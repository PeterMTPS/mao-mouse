# Mão Mouse

Controle o mouse do Windows com as mãos, usando a webcam. A imagem da sua mão aparece na tela no lugar da setinha, e uma pinça entre o polegar e o indicador clica. Com as duas mãos dá para dar zoom, como numa tela de toque.

## Requisitos

- Windows 10 ou 11
- Uma webcam
- [Rust](https://rustup.rs), para compilar

## Compilar e rodar

```
compilar.bat
iniciar.bat
```

O `compilar.bat` gera o `MaoMouse.exe` na pasta do projeto. Ele compila em `%LOCALAPPDATA%\MaoMouse\target`, porque o caminho padrão (`target\` dentro do projeto) pode passar do limite de tamanho de caminho do Windows.

Na primeira vez que vê sua mão, o app pede uma calibração rápida da pinça:

1. mão aberta;
2. polegar no indicador;
3. polegar no dedo médio.

O resultado fica salvo em `ajustes.json`.

## Gestos

| Gesto | Ação |
|---|---|
| Polegar encosta no indicador e solta | Clique |
| Pinça segurada enquanto move a mão | Arrastar |
| Duas pinças rápidas | Clique duplo |
| Polegar encosta no dedo médio | Clique direito |
| Sinal de paz, subindo ou descendo a mão | Rolar |
| Pinça nas duas mãos, afastando ou aproximando | Zoom (toque de dois dedos) |

O clique sai no centro do anel entre o polegar e o indicador.

## Teclas

| Tecla | Ação |
|---|---|
| F6 | Troca o visual: mão real, esqueleto ou só a mira |
| F7 | Mostra ou esconde o painel |
| F8 | Pausa |
| F9 | Calibra de novo |
| Shift+F8 | Fecha |

Com o painel em foco:

- `+` e `-` mudam a sensibilidade;
- `[` e `]` mudam o tamanho da mão na tela.

## Opções

```
MaoMouse.exe [--camera N] [--sem-mouse] [--mostrar-cursor] [--manter-console] [--gpu] [--registro arquivo.csv]
```

- `--camera N`: usa outra câmera (a primeira é a 0).
- `--sem-mouse`: reconhece os gestos sem mexer no mouse.
- `--mostrar-cursor`: não esconde a setinha.
- `--manter-console`: não minimiza o console.
- `--gpu`: roda os modelos na placa de vídeo (DirectML). Para modelos pequenos assim, o processador costuma ser mais rápido.
- `--registro arquivo.csv`: grava, a cada quadro, os pontos das mãos que o modelo viu e se o botão estava apertado. Nenhuma imagem é gravada. Serve para investigar problemas de reconhecimento.

## Problemas comuns

- **Pouca luz:** o app pede para a câmera manter 30 quadros por segundo em vez de alongar a exposição. Mesmo assim a imagem fica escura e com ruído, e a mão fica difícil de reconhecer. Uma luz de frente para você resolve mais que qualquer ajuste.
- **Cliques falhando ou saindo sozinhos:** aperte F9 e calibre de novo, fechando bem a pinça.
- **A setinha sumiu depois de um travamento:** abra e feche o app, ou rode `MaoMouse.exe --restaurar-cursor`.

## Código

- `tracker.rs`: modelos de palma e de pontos da mão, rodando no ONNX Runtime. A palma só é procurada quando falta uma mão. Nos outros quadros, o recorte vem dos pontos do quadro anterior, adiantado pela velocidade da mão.
- `gestures.rs`: transforma os 21 pontos de cada mão em ações. A pinça é medida na imagem, da ponta do polegar até a última falange do dedo. A estimativa de profundidade só serve para não clicar quando a mão está de lado. Os testes usam mãos simuladas (`cargo test`).
- `camera.rs`: captura pelo Media Foundation. Desliga a prioridade da exposição automática para não cair para 15 fps no escuro.
- `win.rs`: cuida da parte do Windows:
  - mouse (`SendInput`) e toque (`InjectTouchInput`);
  - janelas transparentes;
  - atalhos globais.
- `draw.rs` e `text.rs`: desenho das mãos, dos avisos e do painel.

## Modelos

Os arquivos em `models/` são do [OpenCV Zoo](https://github.com/opencv/opencv_zoo): `palm_detection_mediapipe` e `handpose_estimation_mediapipe`, versão 2023feb. São conversões dos modelos do [MediaPipe](https://github.com/google-ai-edge/mediapipe) e estão sob a [licença Apache 2.0](https://www.apache.org/licenses/LICENSE-2.0).
