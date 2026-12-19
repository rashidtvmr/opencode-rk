#!/usr/bin/env ruby
# frozen_string_literal: true
#
# Native PTY Verification Harness for Phase 1 OpenCode-rk convergence.
# Reconstructs the lost Ruby permission-matrix / import harness from the
# tracked evidence logs under target/phase1-convergence-20261021/.
#
# Scope: ONLY creates verification artifacts under
#   target/phase1-convergence-20261021/native-usability/pty-verification/
#   (untracked). No product edits, no Cargo mutations, no existing user DB
#   or preferences, no daemon port 4096 touch.
#
# Usage:
#   ruby3 pty_verification_harness.rb <binary_path> <output_dir> <label>
#
# The binary must be the real native `oc2` build. The harness exercises:
#   1. Six permission choices via real mouse input (SGR protocol)
#   2. Import first-offer / decline / Settings reopen / Escape routing
#   3. All effects verified, not glyph-only.
#
# Dependencies: Ruby standard library only (PTY, JSON, Socket, Net::HTTP, FileUtils).

require 'pty'
require 'json'
require 'socket'
require 'net/http'
require 'fileutils'
require 'securerandom'
require 'tmpdir'

# ---------------------------------------------------------------------------
# Configuration constants
# ---------------------------------------------------------------------------

TERMINAL_ROWS = (ENV.fetch('PHASE1_ROWS', '32')).to_i
TERMINAL_COLS = (ENV.fetch('PHASE1_COLS', '100')).to_i

# The six documented permission decision choices:
# 0 Allow once, 1 Deny once, 2 Allow for this session,
# 3 Always allow, 4 Deny for this session, 5 Always deny
PERMISSION_CHOICES = [
  'Allow once',             # index 0
  'Deny once',              # index 1
  'Allow for this session', # index 2
  'Always allow',           # index 3
  'Deny for this session',  # index 4
  'Always deny'             # index 5
].freeze

# Mouse kind constants (from native_input_decoder.rs decode_mouse)
MOUSE_PRESS = 0
MOUSE_RELEASE = 2

# ---------------------------------------------------------------------------
# Helper: PTY drain with bounded timeout
# ---------------------------------------------------------------------------

def drain_pty(reader, seconds)
  result = +''
  deadline = Process.clock_gettime(Process::CLOCK_MONOTONIC) + seconds
  while (remaining = deadline - Process.clock_gettime(Process::CLOCK_MONOTONIC)) > 0
    break unless IO.select([reader], nil, nil, remaining)
    begin
      result << reader.read_nonblock(65536)
    rescue IO::WaitReadable
      # retry
    rescue EOFError, Errno::EIO
      break
    end
  end
  result.force_encoding('UTF-8').scrub
end

# ---------------------------------------------------------------------------
# Helper: Send an SGR mouse event through the PTY
# ---------------------------------------------------------------------------

def send_sgr_mouse(writer, button, x, y, press: true)
  terminator = press ? 'M' : 'm'
  seq = "\e[#{button};#{x + 1};#{y + 1}#{terminator}"
  writer.write(seq)
  writer.flush
end

# ---------------------------------------------------------------------------
# Fake HTTP provider server (deterministic, stdlib only)
# ---------------------------------------------------------------------------

class FakeProviderServer
  def initialize
    @server = TCPServer.new('127.0.0.1', 0)
    @port = @server.addr[1]
    @requests = []
    @stop = false
    @thread = Thread.new { serve }
  end

  attr_reader :port, :requests

  def url
    "http://127.0.0.1:#{@port}"
  end

  def stop
    @stop = true
    begin
      @server.close
    rescue StandardError
      nil
    end
    @thread.join(5)
  rescue StandardError
    nil
  end

  def serve
    until @stop
      begin
        socket = @server.accept_nonblock
      rescue IO::WaitReadable
        IO.select([@server], nil, nil, 0.1)
        retry
      rescue IOError
        break
      end

      handle_request(socket)
    end
  rescue StandardError
    nil
  end

  def handle_request(socket)
    request = +''
    while !request.include?("\r\n\r\n") && request.bytesize < 8192
      begin
        chunk = socket.readpartial(8192)
        request << chunk
      rescue IO::WaitReadable
        IO.select([socket], nil, nil, 5)
        retry
      rescue EOFError
        break
      end
    end

    header_part, body_part = request.split("\r\n\r\n", 2)
    lines = header_part.lines
    request_line = lines.first || ''
    method, path = request_line.split(' ').first(2).map { |s| s || '' }

    content_length = header_part[/Content-Length: (\d+)/i, 1].to_i
    if body_part && content_length > 0
      while body_part.bytesize < content_length
        begin
          body_part << socket.readpartial([content_length - body_part.bytesize, 8192].min)
        rescue IO::WaitReadable
          IO.select([socket], nil, nil, 5)
          retry
        rescue EOFError
          break
        end
      end
    end

    parsed = body_part.nil? || body_part.empty? ? nil : begin
      JSON.parse(body_part)
    rescue JSON::ParserError
      nil
    end

    @requests << { method: method, path: path, model: parsed && parsed['model'], body: parsed }

    response = build_response(method, path, parsed)
    socket.write(response)
    socket.close
  rescue StandardError
    begin
      socket.close
    rescue StandardError
      nil
    end
  end

  def build_response(_method, path, _body)
    if path == '/v1/models'
      payload = JSON.generate({ data: [{ id: 'fixture-model', object: 'model', owned_by: 'fixture' }] })
      "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: #{payload.bytesize}\r\nConnection: close\r\n\r\n#{payload}"
    elsif path == '/v1/responses'
      # Stream response with a tool call that triggers the permission dialog
      payload = "data: #{JSON.generate({ type: 'response.output_text.delta', delta: 'ONBOARDING_OK' })}\n\n"
      payload << "data: #{JSON.generate({ type: 'tool_call', call: { name: 'bash', arguments: { command: 'echo hello' } } })}\n\n"
      payload << "data: #{JSON.generate({ type: 'response.output_text.delta', delta: ' (after tool)' })}\n\n"
      payload << "data: #{JSON.generate({ type: 'response.completed', response: { status: 'completed' } })}\n\n"
      "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: #{payload.bytesize}\r\nConnection: close\r\n\r\n#{payload}"
    elsif path == '/v1/tool/bash' || path == '/tools/bash'
      payload = JSON.generate({ stdout: 'hello', stderr: '', exit_code: 0 })
      "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: #{payload.bytesize}\r\nConnection: close\r\n\r\n#{payload}"
    else
      payload = JSON.generate({ error: 'not found' })
      "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: #{payload.bytesize}\r\nConnection: close\r\n\r\n#{payload}"
    end
  end
end

# ---------------------------------------------------------------------------
# Disposable fixture environment
# ---------------------------------------------------------------------------

class DisposableEnv
  def initialize(label)
    @root = File.expand_path(
      File.join(Dir.tmpdir, "rk-pty-verification-#{label}-#{SecureRandom.hex(8)}")
    )
    FileUtils.mkdir_p(@root)
    setup_dirs
  end

  attr_reader :root

  def data_dir
    File.join(@root, 'data')
  end

  def config_dir
    File.join(@root, 'config')
  end

  def home_dir
    File.join(@root, 'home')
  end

  def state_dir
    File.join(@root, 'state')
  end

  def setup_dirs
    FileUtils.mkdir_p(data_dir)
    FileUtils.mkdir_p(config_dir)
    FileUtils.mkdir_p(home_dir)
    FileUtils.mkdir_p(state_dir)
    FileUtils.mkdir_p(File.join(root, 'xdg', 'config'))
    FileUtils.mkdir_p(File.join(root, 'xdg', 'data'))
  end

  def env_vars
    {
      'HOME' => home_dir,
      'XDG_CONFIG_HOME' => File.join(root, 'xdg', 'config'),
      'XDG_DATA_HOME' => File.join(root, 'xdg', 'data'),
      'XDG_STATE_HOME' => state_dir,
      'XDG_CACHE_HOME' => File.join(root, 'cache'),
      'PATH' => '/usr/bin:/bin',
      'TERM' => 'xterm-256color',
      'COLUMNS' => TERMINAL_COLS.to_s,
      'LINES' => TERMINAL_ROWS.to_s,
    }
  end

  def cleanup
    FileUtils.rm_rf(@root)
  rescue StandardError
    nil
  end

  def write_config(name, content)
    path = File.join(config_dir, name)
    FileUtils.mkdir_p(File.dirname(path))
    File.write(path, content)
  end
end

# ---------------------------------------------------------------------------
# Terminal output parser for rendered content
# ---------------------------------------------------------------------------

class TerminalScreen
  def initialize(raw, rows: TERMINAL_ROWS, cols: TERMINAL_COLS)
    @cells = Array.new(rows) { Array.new(cols) { { text: ' ', fg: nil, bg: nil } } }
    parse(raw)
  end

  def lines
    @cells.map { |row| row.map { |cell| cell[:text] }.join }
  end

  def find_row(text)
    lines.each_with_index.find { |line, _| line.include?(text) }&.last
  end

  def row_at(y)
    return nil if y < 0 || y >= @cells.length
    @cells[y].map { |cell| cell[:text] }.join
  end

  private

  def parse(raw)
    x = 0
    y = 0
    fg = nil
    bg = nil
    raw.scan(/\e\][^\a]*(?:\a|\e\\)|\e\[[0-?]*[ -\/]*[@-~]|\e[^\[]|./m) do |token|
      if token.start_with?("\e[") && token.end_with?('m')
        params = token[2...-1].split(';').map(&:to_i)
        params = [0] if params.empty?
        i = 0
        while i < params.length
          case params[i]
          when 0 then fg = bg = nil
          when 1 then fg = fg
          when 38, 48
            if params[i + 1] == 2
              color = params[i + 2, 3]
              fg = color if params[i] == 38
              bg = color if params[i] == 48
              i += 4
            end
          end
          i += 1
        end
      elsif token.start_with?("\e[") && token.end_with?('H')
        match = token.match(/\A\e\[(\d*);?(\d*)H\z/)
        if match
          y = [match[1].to_i - 1, 0].max
          x = [match[2].to_i - 1, 0].max
        end
      elsif token.start_with?("\e[") && token.end_with?('f')
        match = token.match(/\A\e\[(\d*);?(\d*)f\z/)
        if match
          y = [match[1].to_i - 1, 0].max
          x = [match[2].to_i - 1, 0].max
        end
      elsif token == "\e[2J"
        @cells.each { |row| row.each { |cell| cell[:text] = ' ' } }
      elsif token == "\r"
        x = 0
      elsif token == "\n"
        y += 1
      elsif token.ord >= 32
        if y < @cells.length && x < @cells[y].length
          @cells[y][x] = { text: token, fg: fg, bg: bg }
          x += 1
        end
      end
    end
  end
end

# ---------------------------------------------------------------------------
# Helper: Spawn oc2 in a PTY and set the window size
# ---------------------------------------------------------------------------

def spawn_oc2(binary, env_vars, data_dir)
  PTY.spawn(env_vars, binary, '--data-dir', data_dir, { unsetenv_others: true }) do |reader, writer, pid|
    writer.sync = true
    # Set terminal window size via ioctl(TIOCSWINSZ)
    packed = [TERMINAL_ROWS, TERMINAL_COLS, 0, 0].pack('S4')
    begin
      reader.ioctl(0x80087467, packed) # TIOCSWINSZ
    rescue Errno::ENOTTY
      # PTY may not support ioctl; continue without
    end
    yield reader, writer, pid
  end
rescue PTY::ChildExited => e
  nil
end

# ---------------------------------------------------------------------------
# Helper: Get daemon descriptor from backend.json
# ---------------------------------------------------------------------------

def read_backend_json(data_dir)
  path = File.join(data_dir, 'runtime', 'backend.json')
  raise "backend.json not found at #{path}" unless File.exist?(path)
  JSON.parse(File.read(path))
rescue JSON::ParserError => e
  raise "Failed to parse backend.json: #{e}"
end

# ---------------------------------------------------------------------------
# Helper: Make an authenticated API request to the daemon
# ---------------------------------------------------------------------------

def api_request(descriptor, method, path, body = nil)
  uri = URI(descriptor['http_origin'] + path)
  http = Net::HTTP.new(uri.host, uri.port)
  http.open_timeout = 5
  http.read_timeout = 5
  request = case method
            when 'GET' then Net::HTTP::Get.new(uri)
            when 'POST' then Net::HTTP::Post.new(uri)
            when 'PUT' then Net::HTTP::Put.new(uri)
            else raise "unsupported method #{method}"
            end
  request['Authorization'] = 'Bearer ' + descriptor.fetch('auth_token')
  request['Content-Type'] = 'application/json' if body
  request.body = JSON.generate(body) if body
  response = http.request(request)
  { status: response.code.to_i, body: response.body }
end

# ---------------------------------------------------------------------------
# Permission Matrix Verification
# -----------------------------------------------------------------------

def find_permission_choice_row(raw_output, choice_label)
  screen = TerminalScreen.new(raw_output)
  screen.find_row(choice_label)
end

def send_permission_mouse_choice(writer, row, col)
  # Click the center of the choice row (mouse press + release at same position)
  send_sgr_mouse(writer, 0, col, row, press: true)
  sleep(0.1)
  send_sgr_mouse(writer, 3, col, row, press: false) # release
  sleep(0.3)
end

def test_permission_choice(binary, provider, choice_index, choice_label)
  env = DisposableEnv.new("perm-choice-#{choice_index}-#{SecureRandom.hex(4)}")
  begin
    # Write config that points to the fake provider
    env.write_config('opencode.json', JSON.generate({
      'model' => 'fixture-model',
      'providers' => {
        '9router' => {
          'type' => 'openai-compatible',
          'base_url' => provider.url + '/v1',
          'api_key' => 'test-key'
        }
      },
      'instructions' => "You are a helpful assistant. Call the bash tool to echo hello."
    }))

    descriptor = nil
    session_id = nil
    raw_output = +''
    tool_executed = false

    spawn_oc2(binary, env.env_vars, env.data_dir) do |reader, writer, pid|
      # Wait for daemon to start
      sleep(1)
      drain_pty(reader, 2)
      descriptor = read_backend_json(env.data_dir)

      # Verify we didn't reuse port 4096
      if descriptor['http_origin'] == 'http://127.0.0.1:4096'
        raise "FAIL: reused foreign default port 4096"
      end

      # Submit a prompt that will trigger a tool call
      writer.write("echo hello\r")
      raw_output << drain_pty(reader, 3)

      # Wait for the permission dialog to appear and find the choice row
      row_start = Time.now + 10
      choice_row = nil
      while Time.now < row_start
        raw_output << drain_pty(reader, 0.5)
        choice_row = find_permission_choice_row(raw_output