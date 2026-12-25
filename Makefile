.PHONY: build test install run clean

build:
	chmod +x scripts/bundle.sh
	./scripts/bundle.sh

test:
	cargo test

install: build
	pkill -x feather-mixer 2>/dev/null || true
	rm -rf /Applications/FeatherMixer.app
	cp -R dist/FeatherMixer.app /Applications/
	@echo "Installed FeatherMixer.app to /Applications"

run:
	open /Applications/FeatherMixer.app

clean:
	cargo clean
	rm -rf dist
