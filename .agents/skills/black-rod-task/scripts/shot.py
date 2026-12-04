#!/usr/bin/env python3
"""Capture desktop or mobile screenshots from the local Black Rod preview."""

import argparse
import base64
import os
from pathlib import Path
from urllib.parse import urlsplit

from selenium import webdriver
from selenium.webdriver.chrome.options import Options
from selenium.webdriver.chrome.service import Service
from selenium.webdriver.common.by import By
from selenium.webdriver.support import expected_conditions as conditions
from selenium.webdriver.support.ui import WebDriverWait


def chrome(mobile):
    options = Options()
    for flag in ("--headless=new", "--disable-dev-shm-usage", "--hide-scrollbars"):
        options.add_argument(flag)
    if mobile:
        options.add_experimental_option("mobileEmulation", {
            "deviceMetrics": {"width": 390, "height": 844, "pixelRatio": 2,
                              "mobile": True, "touch": True},
            "clientHints": {"platform": "Android", "mobile": True},
        })
    else:
        options.add_argument("--window-size=1440,1000")
    if binary := os.environ.get("CHROME_BIN"):
        options.binary_location = binary
    return webdriver.Chrome(
        options=options, service=Service(executable_path=os.environ.get("CHROMEDRIVER_BIN"))
    )


def login(driver, base):
    driver.get(f"{base}/accounts/login/")
    wait = WebDriverWait(driver, 20)
    wait.until(conditions.visibility_of_element_located((By.NAME, "login"))).send_keys("tab")
    driver.find_element(By.NAME, "password").send_keys("password")
    driver.find_element(By.NAME, "password").submit()
    wait.until(lambda browser: urlsplit(browser.current_url).path != "/accounts/login/")


def screenshot(driver, full, selector):
    if selector:
        target = WebDriverWait(driver, 20).until(
            conditions.visibility_of_element_located((By.CSS_SELECTOR, selector))
        )
        return target.screenshot_as_png
    if full:
        return base64.b64decode(driver.execute_cdp_cmd("Page.captureScreenshot", {
            "format": "png", "captureBeyondViewport": True,
        })["data"])
    return driver.get_screenshot_as_png()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", help="Path on the local preview server")
    parser.add_argument("output", type=Path, help="Output PNG")
    parser.add_argument("--port", type=int, default=int(os.environ.get("BR_PORT", "8000")))
    parser.add_argument("--mobile", action="store_true")
    parser.add_argument("--full", action="store_true", help="Capture past the viewport")
    parser.add_argument("--login", action="store_true", help="Sign in with the seeded fixture account")
    parser.add_argument("--click", action="append", default=[], help="Click a CSS selector before capture")
    parser.add_argument("--wait", help="Wait for a CSS selector after any clicks")
    parser.add_argument("--element", help="Capture only the element matching this CSS selector")
    args = parser.parse_args()
    if not args.path.startswith("/") or args.path.startswith("//") or "\\" in args.path:
        parser.error("path must be an absolute path on the local preview, such as /")
    if args.output.suffix != ".png":
        parser.error("output must end in .png")
    base = f"http://127.0.0.1:{args.port}"
    with chrome(args.mobile) as driver:
        if args.login:
            login(driver, base)
        driver.get(base + args.path)
        wait = WebDriverWait(driver, 20)
        wait.until(lambda browser: browser.execute_script("return document.readyState") == "complete")
        for selector in args.click:
            wait.until(conditions.element_to_be_clickable((By.CSS_SELECTOR, selector))).click()
        if args.wait:
            wait.until(conditions.visibility_of_element_located((By.CSS_SELECTOR, args.wait)))
        driver.execute_async_script("const done = arguments[0]; document.fonts.ready.then(() => done());")
        image = screenshot(driver, args.full, args.element)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_bytes(image)
    print(args.output.resolve())


if __name__ == "__main__":
    main()
