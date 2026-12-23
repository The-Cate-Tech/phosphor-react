# SPDX-License-Identifier: GPL-3.0-or-later
.PHONY: flatpak build test check icon licensing appimage tarballs release clean

build:
	cargo build --release --locked

test:
	cargo test --locked

check: build test
	unshare -rn ./target/release/phosphor-react --selftest
	unshare -rn ./target/release/phosphor-react --engine-test

icon:
	python3 scripts/make-icon.py

licensing:
	bash build-aux/gen-licensing.sh

appimage:
	bash build-aux/appimage/build-appimage.sh

flatpak:
	bash build-aux/flatpak/build-flatpak.sh

tarballs:
	bash build-aux/make-tarballs.sh

release: check appimage tarballs

clean:
	cargo clean
	rm -rf dist build-aux/appimage/work
