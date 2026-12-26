ROOT_DIR := $(abspath ..)
CARGO_TARGET_DIR ?= $(ROOT_DIR)/target
RUST_PROFILE ?= release
SWIFT ?= xcrun swift
SWIFTC ?= xcrun swiftc
CODESIGN ?= codesign
CODESIGN_IDENTITY ?= -
CODESIGN_FLAGS ?=
PLISTBUDDY ?= /usr/libexec/PlistBuddy
APPLICATIONS_DIR ?= $(HOME)/Applications

ifeq ($(RUST_PROFILE),release)
CARGO_PROFILE_FLAG := --release
RUST_LIB_DIR := $(CARGO_TARGET_DIR)/release
SWIFT_OPT_FLAGS := -O -whole-module-optimization
SWIFT_PACKAGE_CONFIG := release
else
CARGO_PROFILE_FLAG :=
RUST_LIB_DIR := $(CARGO_TARGET_DIR)/debug
SWIFT_OPT_FLAGS := -Onone
SWIFT_PACKAGE_CONFIG := debug
endif

FFI_INCLUDE_DIR := $(abspath TypeClawFFI/include)
RUST_STATICLIB := $(RUST_LIB_DIR)/libtypeclaw_ffi.a
BUILD_DIR := $(abspath build)
MODULE_CACHE_DIR := $(BUILD_DIR)/clang-module-cache
SMOKE_BIN := $(BUILD_DIR)/typeclaw-staticlib-smoke
APP_NAME := TypeClaw
TYPECLAW_VERSION ?= $(shell cd $(ROOT_DIR) && ./scripts/typeclaw-version.sh)
TYPECLAW_BUNDLE_VERSION ?= $(shell cd $(ROOT_DIR) && ./scripts/typeclaw-bundle-version.sh)
APP_BUNDLE := $(BUILD_DIR)/$(APP_NAME).app
APP_EXECUTABLE := $(APP_BUNDLE)/Contents/MacOS/$(APP_NAME)
APP_INFO_PLIST := Resources/Info.plist
APP_PKGINFO := Resources/PkgInfo
APP_INFO_PLIST_STRINGS := Resources/en.lproj/InfoPlist.strings
ICON_SOURCE := Resources/TypeClaw.png
LEGAL_RESOURCES_DIR := $(APP_BUNDLE)/Contents/Resources/Legal
ICON_TIFF_DIR := $(BUILD_DIR)/$(APP_NAME)-icon-tiffs
ICON_MULTI_TIFF := $(BUILD_DIR)/$(APP_NAME)-icons.tiff
APP_ICON_ICNS := $(APP_BUNDLE)/Contents/Resources/TypeClaw.icns
ICON_SIZES := 16 32 48 128 256 512 1024
ICON_TIFFS := $(foreach size,$(ICON_SIZES),$(ICON_TIFF_DIR)/icon_$(size).tiff)
KIT_SOURCES := $(wildcard Sources/TypeClawKit/*.swift)
SMOKE_SOURCES := $(KIT_SOURCES) $(wildcard Sources/TypeClawSmoke/*.swift)
AGENT_SOURCES := $(KIT_SOURCES) $(wildcard Sources/TypeClawAgent/*.swift)
SWIFT_COMMON_FLAGS := $(SWIFT_OPT_FLAGS) -module-cache-path $(MODULE_CACHE_DIR) -I $(FFI_INCLUDE_DIR)
RUST_LINK_FLAGS := -Xlinker -force_load -Xlinker $(RUST_STATICLIB)
AGENT_FRAMEWORK_FLAGS := -framework AppKit -framework ApplicationServices -framework Carbon -framework ServiceManagement -framework IOKit -framework UserNotifications
KIT_FRAMEWORK_FLAGS := -framework ApplicationServices -framework Carbon

.PHONY: bundle-resources agent-executable all rust-staticlib smoke swift-package check-adhoc-codesign bundle release-universal install-user clean

all: smoke bundle

rust-staticlib:
	cd $(ROOT_DIR) && CARGO_TARGET_DIR=$(CARGO_TARGET_DIR) cargo build $(CARGO_PROFILE_FLAG) -p typeclaw-ffi

$(SMOKE_BIN): $(SMOKE_SOURCES) TypeClawFFI/include/module.modulemap TypeClawFFI/include/typeclaw_shim.h rust-staticlib
	mkdir -p $(BUILD_DIR) $(MODULE_CACHE_DIR)
	$(SWIFTC) $(SWIFT_COMMON_FLAGS) $(SMOKE_SOURCES) $(RUST_LINK_FLAGS) $(KIT_FRAMEWORK_FLAGS) -o $(SMOKE_BIN)

smoke: $(SMOKE_BIN)
	$(SMOKE_BIN)

swift-package: rust-staticlib
	CARGO_TARGET_DIR=$(CARGO_TARGET_DIR) RUST_PROFILE=$(RUST_PROFILE) $(SWIFT) run --package-path . -c $(SWIFT_PACKAGE_CONFIG) typeclaw-staticlib-smoke
	CARGO_TARGET_DIR=$(CARGO_TARGET_DIR) RUST_PROFILE=$(RUST_PROFILE) $(SWIFT) build --package-path . -c $(SWIFT_PACKAGE_CONFIG) --product TypeClaw

$(ICON_TIFF_DIR)/icon_%.tiff: $(ICON_SOURCE)
	mkdir -p $(ICON_TIFF_DIR)
	sips -s format tiff --resampleHeightWidth $* $* $< --out $@ >/dev/null

$(APP_ICON_ICNS): $(ICON_TIFFS)
	mkdir -p $(APP_BUNDLE)/Contents/Resources
	tiffutil -cat $(ICON_TIFFS) -out $(ICON_MULTI_TIFF) >/dev/null 2>/dev/null
	tiff2icns $(ICON_MULTI_TIFF) $(APP_ICON_ICNS)

check-adhoc-codesign:
	@test "$(CODESIGN_IDENTITY)" = "-" || { echo "error: TypeClaw packaging is ad-hoc only; set CODESIGN_IDENTITY=-" >&2; exit 2; }

bundle-resources: $(APP_INFO_PLIST) $(APP_INFO_PLIST_STRINGS) $(APP_PKGINFO) $(APP_ICON_ICNS)
	mkdir -p $(APP_BUNDLE)/Contents/MacOS $(APP_BUNDLE)/Contents/Resources/en.lproj $(LEGAL_RESOURCES_DIR) $(MODULE_CACHE_DIR)
	cp $(APP_INFO_PLIST) $(APP_BUNDLE)/Contents/Info.plist
	$(PLISTBUDDY) -c "Set :CFBundleShortVersionString $(TYPECLAW_VERSION)" $(APP_BUNDLE)/Contents/Info.plist
	$(PLISTBUDDY) -c "Set :CFBundleVersion $(TYPECLAW_BUNDLE_VERSION)" $(APP_BUNDLE)/Contents/Info.plist
	@test "$(TYPECLAW_BUNDLE_VERSION)" != "1" || { echo "error: refusing CFBundleVersion=1" >&2; exit 1; }
	cp $(APP_INFO_PLIST_STRINGS) $(APP_BUNDLE)/Contents/Resources/en.lproj/InfoPlist.strings
	cp $(APP_PKGINFO) $(APP_BUNDLE)/Contents/PkgInfo
	cp $(ROOT_DIR)/LICENSE-MIT $(ROOT_DIR)/NOTICE.md $(ROOT_DIR)/DATA-LICENSE.md $(ROOT_DIR)/README.md $(LEGAL_RESOURCES_DIR)/
	plutil -lint $(APP_BUNDLE)/Contents/Info.plist

agent-executable: $(AGENT_SOURCES) TypeClawFFI/include/module.modulemap TypeClawFFI/include/typeclaw_shim.h
	mkdir -p $(dir $(APP_EXECUTABLE)) $(MODULE_CACHE_DIR)
	$(SWIFTC) $(SWIFT_TARGET_FLAGS) $(SWIFT_COMMON_FLAGS) $(AGENT_SOURCES) $(RUST_LINK_FLAGS) $(AGENT_FRAMEWORK_FLAGS) -o $(APP_EXECUTABLE)

bundle: check-adhoc-codesign bundle-resources rust-staticlib
	$(MAKE) agent-executable
	plutil -p $(APP_BUNDLE)/Contents/Info.plist >/dev/null
	$(CODESIGN) --force --sign "$(CODESIGN_IDENTITY)" $(CODESIGN_FLAGS) $(APP_BUNDLE)
	$(CODESIGN) --verify --strict --verbose=2 $(APP_BUNDLE)
	file $(APP_EXECUTABLE)

release-universal:
	./scripts/package-universal.sh

install-user: bundle
	-pkill -x "$(APP_NAME)" 2>/dev/null
	mkdir -p "$(APPLICATIONS_DIR)"
	ditto "$(APP_BUNDLE)" "$(APPLICATIONS_DIR)/$(APP_NAME).app"
	xattr -cr "$(APPLICATIONS_DIR)/$(APP_NAME).app" || true
	open -g "$(APPLICATIONS_DIR)/$(APP_NAME).app"

clean:
	rm -rf $(BUILD_DIR)
