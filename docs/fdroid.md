# Repositório F-Droid próprio (KaveliPay)

URL pública (pra adicionar no app F-Droid): **https://alcant2026.github.io/kavelipay/repo**

> O GitHub Pages precisa estar ligado uma vez no painel: repo → **Settings → Pages →
> Build and deployment → Deploy from a branch → `gh-pages` / `(root)` → Save**.
> Sem isso a URL acima devolve 404.

## Como é montado

- Diretório de trabalho local: `android/fdroid-repo/` (**gitignored** — contém a chave
  que assina o índice e o `config.yml` com a senha dela).
- Hospedagem: conteúdo de `android/fdroid-repo/repo/` publicado na raiz da branch
  **`gh-pages`** do mesmo repo (GitHub Pages serve em `/kavelipay/repo/...`).
- Assinatura do índice (fingerprint SHA256 público da chave):
  `28AF0FF2A703E6680AA9262D9905DA38A0577745F85B814C15BCBE3B9287A1EA`

## ⚠️ A chave é crítica

`android/fdroid-repo/keystore.p12` (+ senha no `config.yml` do mesmo diretório).
Se perder, ninguém mais recebe atualização por este repo — os usuários teriam que
reinstalar do zero. Faça backup fora do git (pen-drive/cofre). Nunca commite esses
arquivos: o `.gitignore` já cobre `android/fdroid-repo/`.

## Receita de release nova

1. Subir `versionCode`/`versionName` em `android/app/build.gradle.kts`.
2. `./gradlew :app:assembleRelease` em `android/`.
3. Atualizar `CurrentVersion`/`CurrentVersionCode`/`Builds` em
   `android/fdroid-repo/metadata/com.kavelipay.app.yml`.
4. Copiar o APK novo pra `android/fdroid-repo/repo/` (remover o antigo).
5. `cd android/fdroid-repo && ANDROID_SDK_ROOT=$HOME/Android/Sdk ~/.local/bin/fdroid update -c`
6. Publicar: num clone/temp com a branch `gh-pages`, copiar `repo/` pra raiz,
   commit e `git push origin gh-pages`. O Pages atualiza sozinho em ~1 min.
7. Quem adicionou a URL no F-Droid vê a atualização no cliente.
