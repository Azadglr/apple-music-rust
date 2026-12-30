# Arch Linux

`apple-music-rust-bin` installs the program of a GitHub release, without building it.

Every release has it ready, for x86_64:

```sh
sudo pacman -U https://github.com/cheditx/apple-music-rust/releases/latest/download/apple-music-rust-linux-x64.pkg.tar.zst
```

A package installed this way is not updated by `pacman -Syu`: run the line again
for a newer version.

## Publishing on AUR

Not done yet: AUR had suspended new registrations. When they open again, the steps
below work in Git Bash on Windows too.

1. Register at <https://aur.archlinux.org/register>.
2. Make a key: `ssh-keygen -t ed25519 -f ~/.ssh/aur`
3. Paste the whole line of `~/.ssh/aur.pub` in "My Account", field "SSH Public Key".
4. Tell ssh to use it, in `~/.ssh/config`:

   ```
   Host aur.archlinux.org
     User aur
     IdentityFile ~/.ssh/aur
   ```

5. Move the files to the latest release, from the root of this repository:
   `bash packaging/aur/update.sh <version>`
6. Publish them (cloning a name nobody has used gives an empty repository):

   ```sh
   git -c init.defaultBranch=master clone ssh://aur@aur.archlinux.org/apple-music-rust-bin.git ../aur
   cp packaging/aur/PKGBUILD packaging/aur/.SRCINFO ../aur/
   cd ../aur
   git add PKGBUILD .SRCINFO
   git commit -m "apple-music-rust-bin <version>"
   git push origin master
   ```

The same steps 5 and 6 publish every later version.
