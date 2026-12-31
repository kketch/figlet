# Editors

Highlighting and indentation for `.figlet` files.

## VS Code

```sh
cd editors/vscode
npx @vscode/vsce package
code --install-extension figlet-lang-0.1.0.vsix
```

It also highlights the `figlet` code blocks in Markdown files.

JetBrains editors can use the same folder: add `editors/vscode` in *Settings → Editor → TextMate Bundles*.

## Vim and Neovim

With a plugin manager that can load a subfolder, such as vim-plug:

```vim
Plug 'kketch/figlet', { 'rtp': 'editors/vim' }
```

Or without one:

```sh
cp -r editors/vim ~/.vim/pack/figlet/start/figlet                          # Vim
cp -r editors/vim ~/.local/share/nvim/site/pack/figlet/start/figlet        # Neovim
```

Create the `start` folder first if it does not exist.

## Sublime Text

Copy `editors/sublime/Figlet.sublime-syntax` to the `User` folder, which *Preferences → Browse Packages…* opens.

## Emacs

Emacs 29.1 or later:

```elisp
(add-to-list 'load-path "path/to/figlet/editors/emacs")
(require 'figlet-lang-mode)
```

## Tests

`test/sample.figlet` has every construct of the language, and `test/expected.ts` says what each word in it is. The tests open the sample in Vim, Emacs and the engine of VS Code, and compare.

```sh
cd editors/test
npm install
npm test
```
